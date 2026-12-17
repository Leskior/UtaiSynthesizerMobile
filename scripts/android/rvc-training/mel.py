"""Fixed-shape, differentiable RVC mel frontend built from ordinary ops.

The equations mirror Desktop Utai's rvc/mel_processing.py: reflect-pad by
(n_fft-hop)/2, periodic Hann-windowed one-sided STFT magnitude with 1e-6
inside sqrt, librosa mel projection, then log(clamp(mel, min=1e-5)).

The Fourier transform is expressed as a Conv1d with frozen real/imaginary
Fourier kernels so ONNX Runtime 1.19.2 can train through the graph without
an FFT custom op. A fixed segment length keeps the output frame count static.
"""
from __future__ import annotations

import math
from typing import Optional

import torch
from torch import nn
from torch.nn import functional as F
from librosa.filters import mel as librosa_mel_fn


class RVCMelSpectrogram(nn.Module):
    """Desktop Utai-compatible mel spectrogram for a fixed waveform length."""

    def __init__(
        self,
        segment_length: int,
        n_fft: int,
        num_mels: int,
        sampling_rate: int,
        hop_size: int,
        win_size: int,
        fmin: float,
        fmax: Optional[float],
    ) -> None:
        super().__init__()
        if segment_length <= 0 or n_fft <= 0 or hop_size <= 0 or win_size <= 0:
            raise ValueError("segment_length, n_fft, hop_size and win_size must be positive")
        if win_size > n_fft:
            raise ValueError("win_size must not exceed n_fft")
        if fmax is None:
            fmax = float(sampling_rate) / 2
        pad = (n_fft - hop_size) // 2
        padded_length = segment_length + 2 * pad
        if padded_length < n_fft:
            raise ValueError("reflect-padded segment must be at least n_fft samples")
        frames = (padded_length - n_fft) // hop_size + 1
        if segment_length <= pad:
            raise ValueError("reflect padding requires segment_length > (n_fft-hop_size)//2")

        # torch.hann_window(win_size) defaults to periodic=True, matching the
        # desktop reference. Center it in the n_fft frame like torch.stft.
        window = torch.hann_window(win_size, periodic=True, dtype=torch.float32)
        left = (n_fft - win_size) // 2
        full_window = F.pad(window, (left, n_fft - win_size - left)).to(torch.float64)
        t = torch.arange(n_fft, dtype=torch.float64)
        k = torch.arange(n_fft // 2 + 1, dtype=torch.float64).unsqueeze(1)
        phase = (2.0 * math.pi / n_fft) * k * t.unsqueeze(0)
        fourier = torch.cat((torch.cos(phase), -torch.sin(phase)), dim=0)
        kernels = (fourier * full_window.unsqueeze(0)).to(torch.float32)

        # torch.stft's reflect padding is explicitly represented as Gather.
        # ONNX Pad(mode=reflect) has inconsistent gradient support across ORT
        # training kernels, while this fixed index map has a standard Gather VJP.
        if pad:
            reflect_indices = torch.cat(
                (
                    torch.arange(pad, 0, -1, dtype=torch.int64),
                    torch.arange(segment_length, dtype=torch.int64),
                    torch.arange(segment_length - 2, segment_length - pad - 2, -1, dtype=torch.int64),
                )
            )
        else:
            reflect_indices = torch.arange(segment_length, dtype=torch.int64)

        mel = librosa_mel_fn(
            sr=sampling_rate,
            n_fft=n_fft,
            n_mels=num_mels,
            fmin=fmin,
            fmax=fmax,
        )
        self.segment_length = int(segment_length)
        self.n_fft = int(n_fft)
        self.hop_size = int(hop_size)
        self.pad = int(pad)
        self.num_frames = int(frames)
        self.num_mels = int(num_mels)
        self.register_buffer("reflect_indices", reflect_indices, persistent=True)
        self.register_buffer("fourier_kernels", kernels.unsqueeze(1), persistent=True)
        self.register_buffer("mel_basis", torch.from_numpy(mel).float(), persistent=True)

    def forward(self, waveform: torch.Tensor) -> torch.Tensor:
        """Return (batch, num_mels, frames) log-mel for (B,T) or (B,1,T)."""
        if waveform.dim() == 3:
            if waveform.shape[1] != 1:
                raise ValueError("3-D waveform must have a singleton channel")
            waveform = waveform[:, 0, :]
        if waveform.dim() != 2:
            raise ValueError("waveform must have shape (B,T) or (B,1,T)")
        if waveform.shape[-1] != self.segment_length:
            raise ValueError(
                f"expected fixed waveform length {self.segment_length}, got {waveform.shape[-1]}"
            )

        y = waveform.index_select(-1, self.reflect_indices).unsqueeze(1)
        ri = F.conv1d(y, self.fourier_kernels, stride=self.hop_size)
        bins = self.n_fft // 2 + 1
        real, imag = ri[:, :bins, :], ri[:, bins:, :]
        magnitude = torch.sqrt(real.square() + imag.square() + 1e-6)
        mel = torch.matmul(self.mel_basis, magnitude)
        return torch.log(torch.clamp(mel, min=1e-5))


class RVCMelLoss(nn.Module):
    """RVC L1 loss between reference and generated log-mel segments."""

    def __init__(self, frontend: RVCMelSpectrogram, c_mel: float = 45.0) -> None:
        super().__init__()
        self.frontend = frontend
        self.c_mel = float(c_mel)

    def forward(self, generated: torch.Tensor, target_mel: torch.Tensor) -> torch.Tensor:
        generated_mel = self.frontend(generated)
        if target_mel.shape != generated_mel.shape:
            raise ValueError(
                f"target_mel shape {tuple(target_mel.shape)} must match "
                f"generated mel shape {tuple(generated_mel.shape)}"
            )
        # Spell out mean L1 because torch 2.5's legacy ONNX exporter does not
        # lower aten::l1_loss; this is the exact F.l1_loss(reduction="mean") equation.
        return torch.mean(torch.abs(target_mel - generated_mel)) * self.c_mel


def mel_spectrogram_torch(
    y: torch.Tensor,
    n_fft: int,
    num_mels: int,
    sampling_rate: int,
    hop_size: int,
    win_size: int,
    fmin: float,
    fmax: Optional[float],
    *,
    segment_length: Optional[int] = None,
) -> torch.Tensor:
    """Functional convenience wrapper; fixed length is inferred if omitted."""
    length = int(y.shape[-1]) if segment_length is None else int(segment_length)
    frontend = RVCMelSpectrogram(
        length, n_fft, num_mels, sampling_rate, hop_size, win_size, fmin, fmax
    ).to(device=y.device, dtype=y.dtype)
    return frontend(y)
