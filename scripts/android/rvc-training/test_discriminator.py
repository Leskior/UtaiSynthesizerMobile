import json
import os
from pathlib import Path
import time

import numpy as np
import onnx
import onnxruntime as ort
from onnxruntime.training.api import CheckpointState, Module, Optimizer
from graph_tools import make_artifacts


def main():
    root = Path(__file__).resolve().parent
    loss_probe = os.environ.get('UTAI_SCALE_LOSS')
    if loss_probe is not None:
        feature_index = os.environ.get('UTAI_SCALE_FM_LAYER')
        suffix = '' if feature_index is None else f'_feature{feature_index}'
        loss_target = root / f'scale-loss-artifacts-{loss_probe}{suffix}'
        loss_model = onnx.load(root / f'd_scale_loss_{loss_probe}{suffix}.onnx')
        loss_weights = [x.name for x in loss_model.graph.initializer
                        if x.name.endswith(('.weight_g', '.weight_v', '.weight', '.bias'))]
        make_artifacts(loss_model, loss_weights, loss_target, ['fake'])
        loss_options = ort.SessionOptions()
        loss_options.intra_op_num_threads = 4
        loss_options.inter_op_num_threads = 1
        loss_state = CheckpointState.load_checkpoint(loss_target / 'checkpoint')
        loss_session = Module(loss_target / 'training_model.onnx', loss_state,
                              loss_target / 'eval_model.onnx', session_options=loss_options, device='cpu')
        loss_fixture = np.load(root / f'batch_scale_loss_{loss_probe}{suffix}.npz')
        loss_session.lazy_reset_grad()
        result = loss_session(loss_fixture['real'], loss_fixture['fake'])
        loss_value, loss_gradient = result[0], result[-1]
        np.testing.assert_allclose(loss_value, loss_fixture['objective'], atol=3e-5, rtol=5e-5)
        allowed = 3e-5 + 4e-3 * np.abs(loss_fixture['fake_gradient'])
        mismatch = np.flatnonzero(np.abs(loss_gradient-loss_fixture['fake_gradient']).reshape(-1)
                                  > allowed.reshape(-1))
        print('scale loss', loss_probe, 'ORT VJP mismatch', len(mismatch),
              'max abs', float(np.max(np.abs(loss_gradient-loss_fixture['fake_gradient']))), flush=True)
        np.testing.assert_allclose(loss_gradient, loss_fixture['fake_gradient'], atol=3e-5, rtol=4e-3)
        return
    layer_probe = os.environ.get('UTAI_SCALE_LAYER_INDEX')
    if layer_probe is not None:
        layer_target = root / f'scale-layer-artifacts-{layer_probe}'
        layer_model = onnx.load(root / f'd_scale_layer{layer_probe}.onnx')
        layer_weights = [x.name for x in layer_model.graph.initializer
                         if x.name.endswith(('.weight_g', '.weight_v', '.weight', '.bias'))]
        make_artifacts(layer_model, layer_weights, layer_target, ['fake'])
        layer_options = ort.SessionOptions()
        layer_options.intra_op_num_threads = 4
        layer_options.inter_op_num_threads = 1
        layer_state = CheckpointState.load_checkpoint(layer_target / 'checkpoint')
        layer_session = Module(layer_target / 'training_model.onnx', layer_state,
                               layer_target / 'eval_model.onnx', session_options=layer_options, device='cpu')
        layer_fixture = np.load(root / f'batch_scale_layer{layer_probe}.npz')
        layer_session.lazy_reset_grad()
        result = layer_session(layer_fixture['fake'])
        layer_loss, layer_gradient = result[0], result[-1]
        np.testing.assert_allclose(layer_loss, layer_fixture['objective'], atol=3e-5, rtol=5e-5)
        allowed = 3e-5 + 4e-3 * np.abs(layer_fixture['fake_gradient'])
        mismatch = np.flatnonzero(np.abs(layer_gradient-layer_fixture['fake_gradient']).reshape(-1)
                                  > allowed.reshape(-1))
        print('scale layer', layer_probe, 'ORT VJP mismatch', len(mismatch),
              'max abs', float(np.max(np.abs(layer_gradient-layer_fixture['fake_gradient']))), flush=True)
        np.testing.assert_allclose(layer_gradient, layer_fixture['fake_gradient'], atol=3e-5, rtol=4e-3)
        return
    component = os.environ.get('UTAI_DISC_INDEX')
    suffix = f'_disc{component}' if component is not None else ''
    target = root / f'discriminator-artifacts{suffix}'
    model = onnx.load(root / f'd_forward{suffix}.onnx')
    weights = [x.name for x in model.graph.initializer if x.name.endswith(('.weight_g', '.weight_v', '.weight', '.bias'))]
    print('generating', len(weights), flush=True)
    make_artifacts(model, weights, target, ['fake'])
    print('artifacts ready', flush=True)
    options = ort.SessionOptions()
    options.intra_op_num_threads = 4
    options.inter_op_num_threads = 1
    state = CheckpointState.load_checkpoint(target / 'checkpoint')
    session = Module(target / 'training_model.onnx', state, target / 'eval_model.onnx', session_options=options, device='cpu')
    fixture = np.load(root / f'batch{suffix}.npz')
    real, fake = (fixture[n] for n in ('real', 'fake'))
    one, zero = (np.array(x, dtype=np.float32) for x in (1, 0))
    start = time.monotonic()
    session.lazy_reset_grad()
    loss, _, adv, fm, gradient = session(real, fake, zero, one)
    np.testing.assert_allclose(loss, fixture['g_loss'], atol=3e-5, rtol=5e-5)
    allowed = 3e-5 + 4e-3 * np.abs(fixture['fake_gradient'])
    mismatch = np.flatnonzero(np.abs(gradient - fixture['fake_gradient']).reshape(-1) > allowed.reshape(-1))
    print('D VJP mismatch count', len(mismatch), 'of', gradient.size,
          'first indices', mismatch[:64].tolist(), flush=True)
    flat_actual = gradient.reshape(-1)
    flat_expected = fixture['fake_gradient'].reshape(-1)
    print('D VJP samples', [(int(i), float(flat_actual[i]), float(flat_expected[i]))
          for i in mismatch[:16]], flush=True)
    np.testing.assert_allclose(gradient, fixture['fake_gradient'], atol=3e-5, rtol=4e-3)
    print('D gradient passed', float(loss), float(adv), float(fm), float(np.max(np.abs(gradient - fixture['fake_gradient']))), time.monotonic()-start, flush=True)
    session.lazy_reset_grad()
    opt = Optimizer(target / 'optimizer_model.onnx', session)
    opt.set_learning_rate(1e-4)
    key = next(x for x in weights if x.endswith('conv_post.bias'))
    before = state.parameters[key].data.copy()
    loss, *_ = session(real, fake, one, zero)
    np.testing.assert_allclose(loss, fixture['d_loss'], atol=3e-5, rtol=5e-5)
    opt.step()
    updated = state.parameters[key].data
    assert np.max(np.abs(updated-before)) > 1e-6
    print('D update passed', float(loss), float(np.max(np.abs(updated-before))), time.monotonic()-start, flush=True)

if __name__ == '__main__':
    main()
