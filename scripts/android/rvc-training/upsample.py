"""Differentiable ConvTranspose1d rewrite using zero insertion + Conv1d.

This is intended for RVC's group=1 upsampler, while retaining grouped support.
Input weight layout follows torch/ONNX ConvTranspose: [Cin, Cout/groups, K].
"""
from __future__ import annotations

from typing import Sequence

import torch
import torch.nn.functional as F


def _pair(value: int | Sequence[int], name: str) -> tuple[int, int]:
    if isinstance(value, int):
        return value, value
    value = tuple(value)
    if len(value) != 2:
        raise ValueError(f"{name} must be an int or a pair")
    return int(value[0]), int(value[1])


def conv_transpose1d_via_conv1d(
    input: torch.Tensor,
    weight: torch.Tensor,
    bias: torch.Tensor | None = None,
    stride: int = 1,
    padding: int | Sequence[int] = 0,
    output_padding: int | Sequence[int] = 0,
    groups: int = 1,
    dilation: int = 1,
) -> torch.Tensor:
    """Compute exact 1-D transposed convolution via differentiable Conv1d.

    ``padding`` accepts an int (symmetric) or (left, right), matching ONNX's
    ``pads`` ordering. ``weight`` has ConvTranspose layout [Cin, Cout/groups, K].
    All tensor operations remain in PyTorch autograd, including gradients for
    input, weight, and bias.
    """
    if input.ndim != 3 or weight.ndim != 3:
        raise ValueError("input and weight must both be rank-3 [N,C,L]/[Cin,Cout/group,K]")
    stride, dilation, groups = int(stride), int(dilation), int(groups)
    if stride < 1 or dilation < 1 or groups < 1:
        raise ValueError("stride, dilation, and groups must be positive")
    cin, cout_per_group, kernel = weight.shape
    if input.shape[1] != cin or cin % groups:
        raise ValueError("input channels and groups do not match weight")
    if bias is not None and (bias.ndim != 1 or bias.numel() != cout_per_group * groups):
        raise ValueError("bias must have Cout elements")

    pad_left, pad_right = _pair(padding, "padding")
    if isinstance(output_padding, int):
        out_left, out_right = 0, output_padding
    else:
        out_left, out_right = _pair(output_padding, "output_padding")
    if min(pad_left, pad_right, out_left, out_right) < 0:
        raise ValueError("padding and output_padding must be nonnegative")
    if out_left != 0:
        raise ValueError("output_padding is an end extension; its left component must be zero")
    if out_right >= stride:
        raise ValueError("output_padding must be smaller than stride")

    # Insert stride-1 zeros between samples without stack/Unsqueeze. ORT 1.19.2's
    # gradient builder can emit duplicate Unsqueeze gradients for the stack form;
    # fixed Gather + Mul is equivalent and has a standard Gather VJP.
    n, c, length = input.shape

    effective_kernel = dilation * (kernel - 1) + 1
    conv_pad_left = effective_kernel - 1 - pad_left
    conv_pad_right = effective_kernel - 1 - pad_right + out_right
    if conv_pad_left < 0 or conv_pad_right < 0:
        raise ValueError("padding exceeds the effective kernel size")
    # Do the zero insertion and the convolution-domain padding in one Gather /
    # Where expression.  F.pad on a dynamic 1-D tensor is lowered by the legacy
    # exporter to Slice in this graph; ORT 1.19.2's SliceGrad can fail with
    # narrowing_error for the final (longest) upsampler.  Clamping the Gather
    # indices keeps them valid, and Where removes the clamped samples from the
    # padded region while preserving the exact input VJP.
    base_length = (length - 1) * stride + 1
    positions = torch.arange(
        base_length + conv_pad_left + conv_pad_right, device=input.device
    ) - conv_pad_left
    gather_indices = torch.div(positions, stride, rounding_mode='floor')
    gather_indices = torch.clamp(gather_indices, 0, length - 1)
    expanded = torch.index_select(input, -1, gather_indices)
    keep = (
        (positions >= 0)
        & (positions <= base_length - 1)
        & (torch.remainder(positions, stride) == 0)
    )
    expanded = torch.where(keep, expanded, torch.zeros((), dtype=input.dtype, device=input.device))
    # Reorder grouped ConvTranspose [Cin,Cout/group,K] to Conv1d
    # [Cout,Cin/group,K], preserving each group's channel block.
    conv_weight = (
        weight.reshape(groups, cin // groups, cout_per_group, kernel)
        .permute(0, 2, 1, 3)
        .reshape(cout_per_group * groups, cin // groups, kernel)
    )
    reverse = torch.arange(kernel - 1, -1, -1, device=weight.device)
    conv_weight = torch.index_select(conv_weight, -1, reverse)
    conv_weight = conv_weight.contiguous()
    return F.conv1d(
        expanded,
        conv_weight,
        bias=bias,
        stride=1,
        padding=0,
        dilation=dilation,
        groups=groups,
    )


if __name__ == "__main__":
    # Lightweight direct check against PyTorch's native operator.
    torch.manual_seed(7)
    for groups, cin, cout in ((1, 4, 6), (2, 4, 6)):
        x = torch.randn(2, cin, 9, dtype=torch.float64, requires_grad=True)
        w = torch.randn(cin, cout // groups, 5, dtype=torch.float64, requires_grad=True)
        b = torch.randn(cout, dtype=torch.float64, requires_grad=True)
        actual = conv_transpose1d_via_conv1d(
            x, w, b, stride=3, padding=(2, 1), output_padding=1,
            groups=groups, dilation=2,
        )
        expected = F.conv_transpose1d(
            x, w, b, stride=3, padding=0, output_padding=1,
            groups=groups, dilation=2,
        )
        # Native symmetric padding cannot express asymmetric pads, so crop its
        # unpadded result to the same ONNX pads (2,1).
        expected = expected[..., 2: expected.shape[-1] - 1]
        torch.testing.assert_close(actual, expected, rtol=1e-12, atol=1e-12)
        ga = torch.autograd.grad(actual.square().sum(), (x, w, b), retain_graph=True)
        ge = torch.autograd.grad(expected.square().sum(), (x, w, b))
        for left, right in zip(ga, ge):
            torch.testing.assert_close(left, right, rtol=1e-12, atol=1e-12)
    print("forward and input/weight/bias gradients match native ConvTranspose1d")
