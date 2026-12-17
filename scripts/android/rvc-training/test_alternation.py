"""Run the complete alternating CPU loop and serialize its real minibatch for Android."""
from pathlib import Path
import json
import struct
import tempfile
import time

import numpy as np
import onnxruntime as ort
from onnxruntime.training.api import CheckpointState, Module, Optimizer


G_DATA = ('phone', 'pitch', 'pitchf', 'spec', 'lengths', 'speaker', 'indices',
          'posterior_noise', 'source_noise', 'target_mel')
G_EVAL_EXTRA = ('phone_lengths', 'sid', 'rnd')
D_KEY = 'discriminators.0.conv_post.bias'
G_KEY = 'model.dec.conv_post.weight'


class TrainingStage:
    def __init__(self, files, options, checkpoint=None):
        self.state = CheckpointState.load_checkpoint(checkpoint or files / 'checkpoint')
        self.model = Module(files / 'training_model.onnx', self.state, files / 'eval_model.onnx',
                            session_options=options, device='cpu')
        self.optimizer = Optimizer(files / 'optimizer_model.onnx', self.model)
        self.optimizer.set_learning_rate(1e-4)

    def call(self, feeds, train=True):
        if train:
            self.model.train()
            self.model.lazy_reset_grad()
        else:
            self.model.eval()
        return self.model(*(feeds[name] for name in self.model.input_names()))


def step(g, d, batch):
    start = time.monotonic()
    g_input = {name: batch[name] for name in G_DATA}
    g_input['discriminator_vjp'] = np.zeros_like(batch['real'])
    g_eval_input = dict(g_input)
    g_eval_input.update({name: batch[name] for name in G_EVAL_EXTRA})
    g_eval_outputs = g.call(g_eval_input, train=False)
    fake = g_eval_outputs[1]
    one, zero = (np.array(x, dtype=np.float32) for x in (1, 0))
    d_input = dict(real=batch['real'], fake=fake, d_scale=one, g_scale=zero)
    _, d_loss, *_ = d.call(d_input)
    d.optimizer.step()
    d_input.update(d_scale=zero, g_scale=one)
    _, _, adversarial, feature_matching, waveform_vjp = d.call(d_input)
    assert np.isfinite(waveform_vjp).all() and np.max(np.abs(waveform_vjp)) > 0
    g_input['discriminator_vjp'] = waveform_vjp
    _, repeated, mel, kl = g.call(g_input)
    np.testing.assert_allclose(fake, repeated, rtol=1e-4, atol=3e-5)
    g.optimizer.step()
    stats = {n:float(x) for n,x in zip(('d','adv','fm','mel','kl'), (d_loss, adversarial, feature_matching, mel, kl))}
    assert np.isfinite(list(stats.values())).all(), stats
    stats['seconds'] = time.monotonic() - start
    return stats


def save_batch(path, batch):
    tensors = {}
    g_eval = {key: batch[key] for key in (*G_DATA, *G_EVAL_EXTRA)}
    g_train = {key: batch[key] for key in G_DATA}
    g_train['discriminator_vjp'] = np.zeros_like(batch['real'])
    tensors.update({f'geval/{k}':v for k,v in g_eval.items()})
    tensors.update({f'gtrain/{k}':v for k,v in g_train.items()})
    tensors['dtrain/real'] = batch['real']
    with path.open('wb') as stream:
        stream.write(struct.pack('<III', 0x52564354, 1, len(tensors)))
        for name, array in tensors.items():
            encoded = name.encode('utf-8')
            stream.write(struct.pack('<I', len(encoded)))
            stream.write(encoded)
            dtype = {'f': (1, '<f4'), 'i': (4, '<i8')}[array.dtype.kind]
            stream.write(struct.pack('<II', dtype[0], array.ndim))
            stream.write(struct.pack(f'<{array.ndim}Q', *array.shape))
            payload = array.astype(dtype[1], copy=False).tobytes()
            stream.write(struct.pack('<Q', len(payload)))
            stream.write(payload)


def main():
    root = Path(__file__).resolve().parent
    opt = ort.SessionOptions()
    opt.intra_op_num_threads = 4
    opt.inter_op_num_threads = 1
    gf, df = root / 'generator-artifacts', root / 'discriminator-artifacts'
    g, d = TrainingStage(gf, opt), TrainingStage(df, opt)
    batch = np.load(root / 'g_batch.npz')
    assert np.any(batch['pitch'] > 1)
    initial = [stage.state.parameters[key].data.copy() for stage, key in ((g,G_KEY), (d,D_KEY))]
    first = step(g, d, batch)
    updated = [stage.state.parameters[key].data.copy() for stage, key in ((g,G_KEY), (d,D_KEY))]
    assert all(np.max(np.abs(b-a)) > 1e-6 for a,b in zip(initial, updated))
    print('full_step_1', json.dumps(first), flush=True)
    with tempfile.TemporaryDirectory() as temp:
        cg, cd = Path(temp) / 'generator', Path(temp) / 'discriminator'
        CheckpointState.save_checkpoint(g.state, cg, include_optimizer_state=True)
        CheckpointState.save_checkpoint(d.state, cd, include_optimizer_state=True)
        second = step(g, d, batch)
        expected = [stage.state.parameters[key].data.copy() for stage, key in ((g,G_KEY), (d,D_KEY))]
        del g, d
        g, d = TrainingStage(gf, opt, cg), TrainingStage(df, opt, cd)
        replay = step(g, d, batch)
        for key in ('d', 'adv', 'fm', 'mel', 'kl'):
            np.testing.assert_allclose(replay[key], second[key], atol=2e-5, rtol=2e-6)
        for array, (stage,key) in zip(expected, ((g,G_KEY),(d,D_KEY))):
            np.testing.assert_allclose(stage.state.parameters[key].data, array, atol=1e-6, rtol=1e-6)
    print('full_step_2', json.dumps(second), 'resume', json.dumps(replay), flush=True)
    save_batch(root / 'real_batch.bin', batch)
    (root / 'desktop-results.json').write_text(json.dumps({'first':first,'second':second,'resumed':replay}, indent=2))


if __name__ == '__main__':
    main()
