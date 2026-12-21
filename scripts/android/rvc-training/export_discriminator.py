"""Export the portable discriminator using the same weights as the desktop run."""
import json
import os
from pathlib import Path

import numpy as np
import onnxruntime as ort
import torch
from utai_train.rvc.data_utils import TextAudioCollateMultiNSFsid, TextAudioLoaderMultiNSFsid
from utai_train.rvc.infer_pack.commons import slice_segments
from utai_train.rvc.infer_pack.models import MultiPeriodDiscriminatorV2, SynthesizerTrnMs768NSFsid
from utai_train.rvc.losses import discriminator_loss, generator_loss

from desktop_fixture import load_export_hparams, prepare_desktop_fixture
from discriminator import (RVCDiscriminator, ScaleLayerProbe, ScaleLossProbe,
                           ScaleFeaturePairProbe, stable_l1_mean)


def main():
    torch.set_num_threads(4)
    torch.manual_seed(1234)
    work = Path(__file__).resolve().parent
    config = prepare_desktop_fixture(work, json.loads((work.parent / 'desktop-baseline/config.json').read_text()))
    h = load_export_hparams(config)
    samples = h.train.segment_size
    dataset = TextAudioLoaderMultiNSFsid(h.data.training_files, h.data)
    entry = next(i for i, row in enumerate(dataset.audiopaths_and_text) if Path(row[0]).stem.startswith('0_'))
    phone, phone_len, pitch, pitchf, spec, spec_len, wave, _, speaker = TextAudioCollateMultiNSFsid()([dataset[entry]])
    assert (pitchf > 0).any().item()
    generator = SynthesizerTrnMs768NSFsid(h.data.filter_length // 2 + 1,
        samples // h.data.hop_length, **h.model, is_half=False, sr=h.sample_rate)
    generator.load_state_dict(torch.load(config['pretrain_g'], map_location='cpu', weights_only=True)['model'])
    with torch.no_grad():
        fake, ids, *_ = generator(phone, phone_len, pitch, pitchf, spec, spec_len, speaker)
    fake = fake.requires_grad_()
    real = slice_segments(wave, ids.cpu() * h.data.hop_length, samples)
    original = MultiPeriodDiscriminatorV2(h.model.use_spectral_norm)
    original.load_state_dict(torch.load(config['pretrain_d'], map_location='cpu', weights_only=True)['model'])
    portable = RVCDiscriminator(original, samples)
    zero = torch.tensor(0.)
    one = torch.tensor(1.)

    reference = MultiPeriodDiscriminatorV2(h.model.use_spectral_norm)
    reference.load_state_dict(torch.load(config['pretrain_d'], map_location='cpu', weights_only=True)['model'])
    feature_pair_index = os.environ.get('UTAI_SCALE_FEATURE_PAIR')
    if feature_pair_index is not None:
        feature_index = int(feature_pair_index)
        portable_probe = ScaleFeaturePairProbe(portable.discriminators[0], feature_index)
        reference_probe = ScaleFeaturePairProbe(reference.discriminators[0], feature_index)
        with torch.no_grad():
            ref_real, ref_fake = reference_probe(real, fake)
            py_real, py_fake = portable_probe(real, fake)
        path = work / f'd_scale_feature_pair{feature_index}.onnx'
        torch.onnx.export(portable_probe, (real, fake), str(path),
                          input_names=['real', 'fake'], output_names=['real_feature', 'fake_feature'],
                          opset_version=17, dynamo=False, do_constant_folding=False)
        session = ort.InferenceSession(str(path), providers=['CPUExecutionProvider'])
        ort_real, ort_fake = session.run(None, {'real': real.numpy(), 'fake': fake.detach().numpy()})
        for label, a, b in (('portable', py_real.numpy(), py_fake.numpy()),
                             ('onnx', ort_real, ort_fake)):
            delta = a - b
            sign_ref = np.sign(ref_real.numpy() - ref_fake.numpy())
            sign = np.sign(delta)
            changed = sign != sign_ref
            print('feature pair', feature_index, label,
                  'sign flips', int(changed.sum()), 'of', changed.size,
                  'flip near-zero ref', int((changed & (np.abs(ref_real.numpy()-ref_fake.numpy()) < 1e-5)).sum()),
                  'near-zero delta', int((np.abs(delta) < 1e-5).sum()),
                  'max abs delta drift', float(np.max(np.abs(delta-(ref_real.numpy()-ref_fake.numpy())))), flush=True)
            if changed.any():
                positions = np.argwhere(changed)
                for pos in positions[:8]:
                    index = tuple(pos)
                    ref_delta = ref_real.numpy()[index] - ref_fake.numpy()[index]
                    print('sign flip at', index, 'ref_delta', float(ref_delta),
                          label + '_delta', float(delta[index]), flush=True)
        np.savez(work / f'batch_scale_feature_pair{feature_index}.npz',
                 real=real.numpy(), fake=fake.detach().numpy(), ref_real=ref_real.numpy(),
                 ref_fake=ref_fake.numpy())
        return
    loss_probe_name = os.environ.get('UTAI_SCALE_LOSS')
    if loss_probe_name is not None:
        feature_index = os.environ.get('UTAI_SCALE_FM_LAYER')
        feature_index = None if feature_index is None else int(feature_index)
        probe = ScaleLossProbe(portable.discriminators[0], loss_probe_name, feature_index)
        reference_probe = ScaleLossProbe(reference.discriminators[0], loss_probe_name, feature_index)
        expected_objective = reference_probe(real, fake)
        expected_grad = torch.autograd.grad(expected_objective, fake)[0]
        actual_objective = probe(real, fake)
        actual_grad = torch.autograd.grad(actual_objective, fake)[0]
        print('scale loss', loss_probe_name, 'PyTorch VJP max abs',
              float((actual_grad-expected_grad).abs().max()), flush=True)
        suffix = '' if feature_index is None else f'_feature{feature_index}'
        loss_path = work / f'd_scale_loss_{loss_probe_name}{suffix}.onnx'
        torch.onnx.export(probe, (real, fake), str(loss_path), input_names=['real', 'fake'],
                          output_names=['objective'], opset_version=17, dynamo=False,
                          do_constant_folding=False)
        np.savez(work / f'batch_scale_loss_{loss_probe_name}{suffix}.npz', real=real.detach().numpy(),
                 fake=fake.detach().numpy(), objective=expected_objective.detach().numpy(),
                 fake_gradient=expected_grad.detach().numpy())
        print('scale loss exported', loss_probe_name, flush=True)
        return
    layer_probe = os.environ.get('UTAI_SCALE_LAYER_INDEX')
    if layer_probe is not None:
        layer_index = int(layer_probe)
        probe = ScaleLayerProbe(portable.discriminators[0], layer_index)
        reference_scale = reference.discriminators[0]
        with torch.enable_grad():
            expected_objective = ScaleLayerProbe(reference_scale, layer_index)(fake)
            expected_grad = torch.autograd.grad(expected_objective, fake)[0]
        torch.testing.assert_close(probe(fake), expected_objective.detach(), rtol=3e-5, atol=1e-6)
        actual_objective = probe(fake)
        probe_grad = torch.autograd.grad(actual_objective, fake)[0]
        print('scale layer', layer_index, 'PyTorch VJP max abs',
              float((probe_grad - expected_grad).abs().max()), flush=True)
        layer_path = work / f'd_scale_layer{layer_index}.onnx'
        torch.onnx.export(probe, (fake,), str(layer_path), input_names=['fake'],
                          output_names=['objective'], opset_version=17, dynamo=False,
                          do_constant_folding=False)
        np.savez(work / f'batch_scale_layer{layer_index}.npz', fake=fake.detach().numpy(),
                 objective=expected_objective.detach().numpy(), fake_gradient=expected_grad.detach().numpy())
        print('scale layer exported', layer_index, flush=True)
        return
    component = os.environ.get('UTAI_DISC_INDEX')
    if component is None:
        real_out, fake_out, real_features, fake_features = reference(real, fake)
        expected_d = discriminator_loss(real_out, fake_out)[0]
        expected_g = generator_loss(fake_out)[0] + 2 * sum(
            stable_l1_mean(ref, gen) for disc_real, disc_fake in zip(real_features, fake_features)
            for ref, gen in zip(disc_real, disc_fake))
        suffix = ''
    else:
        index = int(component)
        portable.discriminators = torch.nn.ModuleList([portable.discriminators[index]])
        real_out, real_features = reference.discriminators[index](real)
        fake_out, fake_features = reference.discriminators[index](fake)
        expected_d = (1 - real_out).square().mean() + fake_out.square().mean()
        expected_g = (1 - fake_out).square().mean() + 2 * sum(
            stable_l1_mean(ref, gen) for ref, gen in zip(real_features, fake_features))
        suffix = f'_disc{index}'
    expected_grad = torch.autograd.grad(expected_g, fake)[0]
    result = portable(real, fake, zero, one)
    actual_grad = torch.autograd.grad(result[0], fake)[0]
    torch.testing.assert_close(result[1], expected_d, rtol=1e-5, atol=1e-6)
    torch.testing.assert_close(result[0], expected_g, rtol=3e-5, atol=1e-6)
    delta = (actual_grad - expected_grad).abs()
    bad = delta > (1e-5 + 1e-3 * expected_grad.abs())
    print('CPU D VJP mismatch', int(bad.sum()), 'max_abs', float(delta.max()),
          'indices', bad.reshape(-1).nonzero().reshape(-1)[:80].tolist(), flush=True)
    if (os.environ.get('UTAI_USE_NATIVE_GROUPED_CONV1D') != '1'
            and os.environ.get('UTAI_DISC_INDEX') is None):
        torch.testing.assert_close(actual_grad, expected_grad, rtol=1e-3, atol=1e-5)
    print('D FP32 parity', float(expected_d.detach()), float(expected_g.detach()),
          float((actual_grad-expected_grad).abs().max()), flush=True)
    # Export full RVC D with both losses selected by scalar inputs. The native
    # driver calls optimizer only for the discriminator objective.
    torch.onnx.export(portable, (real, fake, one, zero), str(work/f'd_forward{suffix}.onnx'),
        input_names=['real', 'fake', 'd_scale', 'g_scale'], output_names=['objective', 'loss_d', 'loss_adv', 'loss_fm'],
        opset_version=17, dynamo=False, do_constant_folding=False)
    np.savez(work/f'batch{suffix}.npz', real=real.detach().numpy(), fake=fake.detach().numpy(),
        d_loss=expected_d.detach().numpy(), g_loss=expected_g.detach().numpy(), fake_gradient=expected_grad.detach().numpy(),
        phone=phone.numpy(), phone_len=phone_len.numpy(), pitch=pitch.numpy(), pitchf=pitchf.numpy(),
        spec=spec.numpy(), spec_len=spec_len.numpy(), wave=wave.numpy(), speaker=speaker.numpy(), ids=ids.cpu().numpy())
    print('D exported', flush=True)


if __name__ == '__main__':
    main()
