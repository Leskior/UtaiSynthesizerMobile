import json
from pathlib import Path
from types import MethodType
from unittest.mock import patch

import numpy as np
import torch
from utai_train.rvc.data_utils import TextAudioCollateMultiNSFsid, TextAudioLoaderMultiNSFsid
from utai_train.rvc.infer_pack.attentions import MultiHeadAttention
from utai_train.rvc.infer_pack.commons import slice_segments
from utai_train.rvc.infer_pack.models import SynthesizerTrnMs768NSFsid
from utai_train.rvc.losses import kl_loss
from utai_train.rvc.mel_processing import mel_spectrogram_torch, spec_to_mel_torch

from desktop_fixture import load_export_hparams, prepare_desktop_fixture
from generator import RVCGenerator, RVCInference


def split_relative_head_matmuls(model):
    """Apply shared relative embeddings one head at a time, then concatenate.

    This is algebraically identical to broadcasting the shared embedding over the
    head axis, while avoiding a ReduceSum gradient through Expand/MatMul broadcast.
    """
    def relative_keys(self, query, embeddings):
        return torch.cat([
            torch.matmul(query[:, head:head + 1], embeddings.unsqueeze(0).transpose(-2, -1))
            for head in range(self.n_heads)
        ], dim=1)

    def relative_values(self, weights, embeddings):
        return torch.cat([
            torch.matmul(weights[:, head:head + 1], embeddings.unsqueeze(0))
            for head in range(self.n_heads)
        ], dim=1)

    for module in model.modules():
        if isinstance(module, MultiHeadAttention) and module.window_size is not None:
            module._matmul_with_relative_keys = MethodType(relative_keys, module)
            module._matmul_with_relative_values = MethodType(relative_values, module)


def dynamic_relative_position_maps(model):
    """Replace length-to-Python-int reshapes with dynamic gather index maps."""
    def relative_to_absolute(self, x):
        length = torch._shape_as_tensor(x)[2]
        position = torch.arange(length, dtype=torch.long, device=x.device)
        relative_index = position[None, :] - position[:, None] + (length - 1)
        index = relative_index.unsqueeze(0).unsqueeze(0).expand(
            x.shape[0], x.shape[1], -1, -1
        )
        return torch.gather(x, 3, index)

    def absolute_to_relative(self, x):
        length = torch._shape_as_tensor(x)[2]
        position = torch.arange(length, dtype=torch.long, device=x.device)
        relative_position = torch.arange(2 * length - 1, dtype=torch.long, device=x.device)
        absolute_index = position[:, None] + relative_position[None, :] - (length - 1)
        valid = (absolute_index >= 0) & (absolute_index < length)
        index = absolute_index.clamp(0, length - 1).unsqueeze(0).unsqueeze(0).expand(
            x.shape[0], x.shape[1], -1, -1
        )
        values = torch.gather(x, 3, index)
        return values * valid.to(dtype=x.dtype).unsqueeze(0).unsqueeze(0)

    for module in model.modules():
        if isinstance(module, MultiHeadAttention) and module.window_size is not None:
            # Verify the gather maps are exactly the desktop relative-position shuffles.
            for length in (4, 7):
                rel = torch.arange(1 * 2 * length * (2 * length - 1), dtype=torch.float32)
                rel = rel.reshape(1, 2, length, 2 * length - 1)
                torch.testing.assert_close(
                    relative_to_absolute(module, rel),
                    module._relative_position_to_absolute_position(rel),
                    rtol=0, atol=0,
                )
                absolute = torch.arange(1 * 2 * length * length, dtype=torch.float32)
                absolute = absolute.reshape(1, 2, length, length)
                torch.testing.assert_close(
                    absolute_to_relative(module, absolute),
                    module._absolute_position_to_relative_position(absolute),
                    rtol=0, atol=0,
                )
            module._relative_position_to_absolute_position = MethodType(relative_to_absolute, module)
            module._absolute_position_to_relative_position = MethodType(absolute_to_relative, module)


def main():
    torch.set_num_threads(4)
    work = Path(__file__).resolve().parent
    config = prepare_desktop_fixture(work, json.loads((work.parent / 'desktop-baseline/config.json').read_text()))
    h = load_export_hparams(config)
    ds = TextAudioLoaderMultiNSFsid(h.data.training_files, h.data)
    entry = next(i for i, row in enumerate(ds.audiopaths_and_text) if Path(row[0]).stem.startswith('0_'))
    phone, lengths, pitch, pitchf, spec, spec_len, wave, _, speaker = TextAudioCollateMultiNSFsid()([ds[entry]])
    assert torch.equal(lengths, spec_len)
    model = SynthesizerTrnMs768NSFsid(h.data.filter_length // 2 + 1,
        h.train.segment_size // h.data.hop_length, **h.model, is_half=False, sr=h.sample_rate)
    model.load_state_dict(torch.load(config['pretrain_g'], map_location='cpu', weights_only=True)['model'])
    split_relative_head_matmuls(model)
    dynamic_relative_position_maps(model)
    original_random = torch.randn_like
    noise = []
    def capture_random(tensor, *args, **kwargs):
        value = original_random(tensor, *args, **kwargs)
        noise.append(value)
        return value
    torch.manual_seed(1234)
    with patch.object(torch, 'randn_like', capture_random):
        original, start, _, mask, (_, z, prior_mean, prior_log, _, posterior_log) = model(phone, lengths, pitch, pitchf, spec, lengths, speaker)
    assert noise[0].shape == z.shape
    source_noise = noise[1]
    cfg = h.data
    frame_count = h.train.segment_size // cfg.hop_length
    indices = start[:, None] + torch.arange(frame_count)[None, :]
    target = slice_segments(spec_to_mel_torch(spec, cfg.filter_length,
        cfg.n_mel_channels, cfg.sampling_rate, cfg.mel_fmin, cfg.mel_fmax), start, frame_count)
    real = slice_segments(wave, start * cfg.hop_length, h.train.segment_size)
    original_mel = mel_spectrogram_torch(original.squeeze(1), cfg.filter_length, cfg.n_mel_channels,
        cfg.sampling_rate, cfg.hop_length, cfg.win_length, cfg.mel_fmin, cfg.mel_fmax)
    mel = (target-original_mel).abs().mean()*h.train.c_mel
    kl = kl_loss(z, posterior_log, prior_mean, prior_log, mask)*h.train.c_kl
    vjp = torch.zeros_like(original)
    with torch.no_grad():
        vjp[0, 0, ::100] = 0.012
    original_objective = mel + kl + (vjp * original).sum()
    key = 'dec.conv_post.weight'
    original_grad = torch.autograd.grad(original_objective, dict(model.named_parameters())[key])[0]
    generator = RVCGenerator(model, h)
    args = (phone, pitch, pitchf, spec, lengths, speaker, indices, noise[0], source_noise, target, vjp)
    names = ('phone', 'pitch', 'pitchf', 'spec', 'lengths', 'speaker', 'indices',
             'posterior_noise', 'source_noise', 'target_mel', 'discriminator_vjp')
    objective, audio, new_mel, new_kl = generator(*args)
    torch.testing.assert_close(audio, original, rtol=2e-3, atol=7e-5)
    torch.testing.assert_close(new_mel, mel, rtol=2e-4, atol=4e-4)
    torch.testing.assert_close(new_kl, kl, rtol=1e-5, atol=1e-5)
    gradient = torch.autograd.grad(objective, dict(model.named_parameters())[key])[0]
    torch.testing.assert_close(gradient, original_grad, rtol=8e-3, atol=3e-3)
    print('G FP32 parity', tuple(audio.shape), float((audio-original).abs().max().detach()), float((gradient-original_grad).abs().max()), flush=True)
    torch.onnx.export(generator, args, str(work/'g_forward.onnx'), input_names=list(names),
        output_names=['objective', 'audio', 'loss_mel', 'loss_kl'],
        dynamic_axes={'phone': {1: 'seq_len'}, 'pitch': {1: 'seq_len'},
                      'pitchf': {1: 'seq_len'}, 'spec': {2: 'seq_len'},
                      'posterior_noise': {2: 'seq_len'}},
        opset_version=17, dynamo=False, do_constant_folding=False)
    # Export an inference-only branch with the official converter input names.
    # It shares parameter names (model.*) with the training graph so ORT's
    # TrainingSession can later export the updated weights from the same state.
    inference = RVCInference(generator.model).eval()
    infer_args = (phone, lengths, pitch, pitchf, speaker, noise[0] * 0.66666)
    torch.onnx.export(inference, infer_args, str(work/'g_inference.onnx'),
        input_names=['phone', 'phone_lengths', 'pitch', 'pitchf', 'sid', 'rnd'],
        output_names=['audio'],
        dynamic_axes={'phone': {1: 'seq_len'}, 'pitch': {1: 'seq_len'},
                      'pitchf': {1: 'seq_len'}, 'rnd': {2: 'seq_len'},
                      'audio': {2: 'audio_len'}},
        opset_version=17, dynamo=False, do_constant_folding=False)
    np.savez(work/'g_batch.npz', **dict(zip(names, (x.detach().numpy() for x in args))),
        phone_lengths=lengths.numpy(), sid=speaker.numpy(),
        rnd=(noise[0] * 0.66666).detach().numpy(), real=real.numpy(),
        ref_audio=original.detach().numpy(), ref_gradient=gradient.detach().numpy(),
        ref_mel=new_mel.detach().numpy(), ref_kl=new_kl.detach().numpy(), ref_loss=objective.detach().numpy())
    print('G exported', len(list(generator.parameters())), 'plus standard inference graph', flush=True)

if __name__ == '__main__':
    main()
