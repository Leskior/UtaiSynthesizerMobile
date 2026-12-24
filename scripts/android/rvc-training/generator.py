"""RVC v2 generator training graph with explicit stochastic inputs."""
import torch
from torch import nn
from torch.nn import functional as F

from discriminator import TrainingConv
from mel import RVCMelLoss, RVCMelSpectrogram
from upsample import conv_transpose1d_via_conv1d


class UpsampleConv(TrainingConv):
    def __init__(self, conv):
        super().__init__(conv)
        self.output_padding = conv.output_padding

    def forward(self, x):
        return conv_transpose1d_via_conv1d(x, self.kernel(), self.bias,
            self.stride[0], self.padding[0], self.output_padding[0], self.groups, self.dilation[0])


def replace_convs(module):
    for name, child in list(module.named_children()):
        if isinstance(child, nn.ConvTranspose1d):
            setattr(module, name, UpsampleConv(child))
        elif isinstance(child, (nn.Conv1d, nn.Conv2d)) and hasattr(child, 'weight_g'):
            setattr(module, name, TrainingConv(child))
        else:
            replace_convs(child)


class RVCGenerator(nn.Module):
    def __init__(self, generator, config):
        super().__init__()
        self.model = generator
        replace_convs(generator)
        data = config.data
        self.mel_loss = RVCMelLoss(RVCMelSpectrogram(config.train.segment_size, data.filter_length,
            data.n_mel_channels, data.sampling_rate, data.hop_length, data.win_length,
            data.mel_fmin, data.mel_fmax), config.train.c_mel)
        self.c_kl = config.train.c_kl

    def synthesis(self, phone, pitch, pitchf, spec, lengths, speaker, indices,
                  posterior_noise, source_noise):
        model = self.model
        condition = model.emb_g(speaker).unsqueeze(-1)
        prior_mean, prior_log, _ = model.enc_p(phone, pitch, lengths)
        posterior = model.enc_q
        mask = (torch.arange(spec.shape[-1], device=spec.device)[None, :] < lengths[:, None]).unsqueeze(1).to(spec.dtype)
        features = posterior.pre(spec) * mask
        features = posterior.enc(features, mask, g=condition)
        mean, logs = (posterior.proj(features) * mask).chunk(2, dim=1)
        z = (mean + posterior_noise * torch.exp(logs)) * mask
        z_prior = model.flow(z, mask, g=condition)
        z_slice = z.gather(-1, indices[:, None, :].expand(-1, z.shape[1], -1))
        dec = model.dec
        frame_count = indices.shape[1]
        pitchf_slice = pitchf.gather(-1, indices[:, :1] + torch.arange(frame_count, device=indices.device)[None, :])
        # RVC NSF source with randomness made explicit so the graph is reproducible
        # in parity checks while retaining gradients through the trained l_linear.
        f0 = pitchf_slice.unsqueeze(-1)
        rad_values = torch.remainder(f0 / dec.m_source.l_sin_gen.sampling_rate, 1.0)
        phase = torch.cumsum(rad_values, dim=1) * dec.upp
        phase = F.interpolate(phase.transpose(1, 2), scale_factor=float(dec.upp),
                              mode='linear', align_corners=True).transpose(1, 2)
        phase = torch.remainder(phase, 1.0)
        rad_values = F.interpolate(rad_values.transpose(1, 2), scale_factor=float(dec.upp),
                                    mode='nearest').transpose(1, 2)
        wrap = (phase[:, 1:, :] - phase[:, :-1, :] < 0).to(rad_values.dtype) * -1.0
        correction = torch.cat((torch.zeros_like(rad_values[:, :1, :]), wrap), dim=1)
        sine = torch.sin(torch.cumsum(rad_values + correction, dim=1) * (2.0 * torch.pi)) * 0.1
        uv = F.interpolate((f0 > 0).to(sine.dtype).transpose(1, 2), scale_factor=float(dec.upp),
                            mode='nearest').transpose(1, 2)
        noise_amp = uv * 0.003 + (1.0 - uv) * (0.1 / 3.0)
        sine = sine * uv + noise_amp * source_noise
        source = torch.tanh(dec.m_source.l_linear(sine)).transpose(1, 2)
        x = dec.conv_pre(z_slice) + dec.cond(condition)
        for stage, (conv, noise_conv) in enumerate(zip(dec.ups, dec.noise_convs)):
            x = conv(F.leaky_relu(x, dec.lrelu_slope)) + noise_conv(source)
            offset = stage * dec.num_kernels
            total = dec.resblocks[offset](x)
            for index in range(1, dec.num_kernels):
                total = total + dec.resblocks[offset + index](x)
            x = total / dec.num_kernels
        audio = dec.conv_post(F.leaky_relu(x)).tanh()
        kl = prior_log - logs - 0.5 + 0.5 * (z_prior - prior_mean).square() * torch.exp(-2 * prior_log)
        return audio, (kl * mask).sum() / mask.sum() * self.c_kl

    def forward(self, phone, pitch, pitchf, spec, lengths, speaker, indices, posterior_noise, source_noise,
                target_mel, discriminator_vjp):
        audio, kl = self.synthesis(phone, pitch, pitchf, spec, lengths, speaker, indices,
                                   posterior_noise, source_noise)
        mel = self.mel_loss(audio, target_mel)
        # d/d(audio) of this term is the exact adjoint computed with the updated D.
        objective = mel + kl + (audio * discriminator_vjp).sum()
        return objective, audio, mel.clone(), kl.clone()


class RVCInference(nn.Module):
    """Standard RVC conversion signature over the same trainable G parameters."""

    def __init__(self, synthesizer):
        super().__init__()
        self.model = synthesizer

    def forward(self, phone, phone_lengths, pitch, pitchf, sid, rnd):
        model = self.model
        condition = model.emb_g(sid).unsqueeze(-1)
        mean, logs, mask = model.enc_p(phone, pitch, phone_lengths)
        z_prior = (mean + torch.exp(logs) * rnd) * mask
        z = model.flow(z_prior, mask, g=condition, reverse=True)
        return model.dec(z * mask, pitchf, g=condition)


def export_inference_branch(model, args, path):
    """Trace the mobile eval branch with the stock converter's NSF oscillator."""
    from converter.architectures.rvc_v2 import SineGen

    source = model.dec.m_source
    original = source.l_sin_gen
    stable = SineGen(
        original.sampling_rate,
        harmonic_num=original.harmonic_num,
        sine_amp=original.sine_amp,
        noise_std=original.noise_std,
        voiced_threshold=original.voiced_threshold,
    )
    # The oscillator has no weights. Keep l_linear and all other model.* names
    # unchanged for ORT checkpoint substitution. Training keeps the original
    # stochastic-input synthesis path and is exported before this branch.
    training_modes = [(module, module.training) for module in model.modules()]
    source.l_sin_gen = stable
    try:
        torch.onnx.export(RVCInference(model).eval(), args, str(path),
            input_names=['phone', 'phone_lengths', 'pitch', 'pitchf', 'sid', 'rnd'],
            output_names=['audio'],
            dynamic_axes={'phone': {1: 'seq_len'}, 'pitch': {1: 'seq_len'},
                          'pitchf': {1: 'seq_len'}, 'rnd': {2: 'seq_len'},
                          'audio': {2: 'audio_len'}},
            opset_version=17, dynamo=False, do_constant_folding=False)
    finally:
        source.l_sin_gen = original
        for module, training in training_modes:
            module.training = training
