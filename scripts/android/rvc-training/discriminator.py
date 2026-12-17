"""RVC v2 discriminator with ONNX CPU-training-compatible primitives."""
from copy import deepcopy
import os

import torch
from torch import nn
from torch.nn import functional as F

FEATURE_MATCHING_ZERO_EPS = 1e-6


def stable_l1_mean(reference, generated):
    """Use the valid zero subgradient inside the FP32 cancellation zone."""
    delta = reference - generated
    absolute = delta.abs()
    return torch.where(absolute > FEATURE_MATCHING_ZERO_EPS, absolute, torch.zeros_like(absolute)).mean()


class TrainingConv(nn.Module):
    """Preserve original weight-normalization parameters and optimizer coordinates."""

    def __init__(self, conv):
        super().__init__()
        self.stride = conv.stride
        self.padding = conv.padding
        self.dilation = conv.dilation
        self.groups = conv.groups
        self.rank = conv.weight.ndim - 2
        self.bias = conv.bias
        if hasattr(conv, 'weight_g') and hasattr(conv, 'weight_v'):
            self.weight_g = conv.weight_g
            self.weight_v = conv.weight_v
            self.register_parameter('weight', None)
            self.reduce_axes = tuple(range(1, conv.weight.ndim))
        else:
            self.weight = conv.weight
            self.register_parameter('weight_g', None)
            self.register_parameter('weight_v', None)

    def kernel(self):
        if self.weight_v is None:
            return self.weight
        norm = self.weight_v.square().sum(dim=self.reduce_axes, keepdim=True).sqrt()
        return self.weight_v * (self.weight_g / norm)

    def forward(self, x):
        weight = self.kernel()
        if self.rank == 2:
            return F.conv2d(x, weight, self.bias, self.stride, self.padding, self.dilation, self.groups)
        if self.groups == 1 or os.environ.get('UTAI_USE_NATIVE_GROUPED_CONV1D') == '1':
            return F.conv1d(x, weight, self.bias, self.stride, self.padding, self.dilation, self.groups)
        if os.environ.get('UTAI_SPLIT_GROUPED_CONV1D') == '1':
            x2 = x.unsqueeze(-2)
            in_per_group = weight.shape[1]
            out_per_group = weight.shape[0] // self.groups
            outputs = []
            for group in range(self.groups):
                inputs = x2[:, group * in_per_group:(group + 1) * in_per_group]
                kernels = weight[group * out_per_group:(group + 1) * out_per_group].unsqueeze(-2)
                bias = None if self.bias is None else self.bias[group * out_per_group:(group + 1) * out_per_group]
                outputs.append(F.conv2d(inputs, kernels, bias, (1, *self.stride),
                                        (0, *self.padding), (1, *self.dilation), 1))
            return torch.cat(outputs, dim=1).squeeze(-2)
        # ORT v1.19.2 CPU ConvGrad's grouped rank-1 dX path uses the full channel
        # count during per-group col2im. A singleton-height rank-2 Conv avoids it.
        out = F.conv2d(x.unsqueeze(-2), weight.unsqueeze(-2), self.bias,
                       (1, *self.stride), (0, *self.padding), (1, *self.dilation), self.groups)
        return out.squeeze(-2)


class PeriodDiscriminator(nn.Module):
    def __init__(self, source, samples):
        super().__init__()
        self.period = source.period
        pad = (-samples) % self.period
        if pad >= samples:
            raise ValueError('Waveform must be longer than its reflection padding')
        reflected = torch.arange(samples - 2, samples - pad - 2, -1, dtype=torch.long)
        self.register_buffer('reflected', reflected)
        self.convs = nn.ModuleList(TrainingConv(conv) for conv in source.convs)
        self.conv_post = TrainingConv(source.conv_post)

    def forward(self, x):
        if self.reflected.numel():
            x = torch.cat((x, torch.index_select(x, -1, self.reflected)), dim=-1)
        x = x.reshape(x.shape[0], x.shape[1], -1, self.period)
        return discriminator_scores(self, x)


def discriminator_scores(module, x):
    features = []
    for conv in module.convs:
        x = F.leaky_relu(conv(x), 0.1)
        features.append(x)
    x = module.conv_post(x)
    features.append(x)
    return x.flatten(1), features


class ScaleLayerProbe(nn.Module):
    """Expose one intermediate scale-discriminator activation for VJP isolation."""

    def __init__(self, discriminator, layer_index):
        super().__init__()
        self.convs = discriminator.convs
        self.conv_post = discriminator.conv_post
        self.layer_index = layer_index

    def forward(self, waveform):
        x = waveform
        for index, conv in enumerate(self.convs):
            x = F.leaky_relu(conv(x), 0.1)
            if index == self.layer_index:
                return x.square().mean()
        if self.layer_index == len(self.convs):
            return self.conv_post(x).square().mean()
        raise ValueError(f'Invalid scale discriminator layer index {self.layer_index}')


class ScaleLossProbe(nn.Module):
    """Expose scale-discriminator adversarial or feature-matching loss alone."""

    def __init__(self, discriminator, loss_name, feature_index=None):
        super().__init__()
        self.discriminator = discriminator
        self.loss_name = loss_name
        self.feature_index = feature_index

    def forward(self, real, fake):
        real_score, real_features = self.discriminator(real)
        fake_score, fake_features = self.discriminator(fake)
        if self.loss_name == 'adv':
            return (1 - fake_score).square().mean()
        if self.loss_name == 'fm':
            indices = (range(len(real_features)) if self.feature_index is None
                       else (self.feature_index,))
            return 2 * sum(stable_l1_mean(real_features[index], fake_features[index])
                           for index in indices)
        raise ValueError(f'Invalid scale discriminator loss {self.loss_name}')


class ScaleFeaturePairProbe(nn.Module):
    """Expose the real/fake tensors feeding one scale feature-matching term."""

    def __init__(self, discriminator, feature_index):
        super().__init__()
        self.discriminator = discriminator
        self.feature_index = feature_index

    def forward(self, real, fake):
        _, real_features = self.discriminator(real)
        _, fake_features = self.discriminator(fake)
        return real_features[self.feature_index], fake_features[self.feature_index]


class RVCDiscriminator(nn.Module):
    def __init__(self, original, samples):
        super().__init__()
        for layer in original.modules():
            if hasattr(layer, 'weight_orig'):
                raise ValueError('Spectral normalization is outside the RVC v2 40k fixture')
        scale = original.discriminators[0]
        scale.convs = nn.ModuleList(TrainingConv(conv) for conv in scale.convs)
        scale.conv_post = TrainingConv(scale.conv_post)
        self.discriminators = nn.ModuleList([scale, *(
            PeriodDiscriminator(source, samples) for source in original.discriminators[1:])])

    def forward(self, real, fake, discriminator_scale, generator_scale):
        # Both objectives are evaluated against current D weights. When D trains,
        # fake is detached at the caller. During G backprop D is left unchanged.
        d_loss = real.new_zeros(())
        adv = real.new_zeros(())
        fm = real.new_zeros(())
        for disc in self.discriminators:
            real_score, real_features = disc(real)
            fake_score, fake_features = disc(fake)
            d_loss = d_loss + (1 - real_score).square().mean() + fake_score.square().mean()
            adv = adv + (1 - fake_score).square().mean()
            for ref, gen in zip(real_features, fake_features):
                fm = fm + stable_l1_mean(ref, gen)
        fm = fm * 2
        objective = discriminator_scale * d_loss + generator_scale * (adv + fm)
        return objective, d_loss, adv, fm
