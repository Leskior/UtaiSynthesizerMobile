from pathlib import Path
import copy
import time
import numpy as np
import onnx
import onnxruntime as ort
from onnxruntime.training.api import CheckpointState, Module, Optimizer
from graph_tools import make_artifacts


def merge_inference_branch(eval_path, inference_path):
    """Add the standard RVC infer graph to eval only, without slowing train steps."""
    model = onnx.load(eval_path)
    inference = onnx.load(inference_path)
    graph = model.graph
    input_names = {value.name for value in graph.input}
    initializer_names = {value.name for value in graph.initializer}

    # Training and inference exports use the same `model.*` initializer names.
    # Reuse the eval graph's values so TrainingSession can substitute checkpoint
    # weights when exportModelForInference is called after training.
    renamed_initializers = {}
    for value in inference.graph.initializer:
        if value.name.startswith('model.'):
            if value.name not in initializer_names and value.name not in input_names:
                graph.initializer.append(copy.deepcopy(value))
                initializer_names.add(value.name)
        else:
            renamed = f'rvc_infer_const/{value.name}'
            renamed_initializers[value.name] = renamed
            value_copy = copy.deepcopy(value)
            value_copy.name = renamed
            graph.initializer.append(value_copy)
            initializer_names.add(renamed)

    value_names = {}
    for node in inference.graph.node:
        for output_name in node.output:
            if output_name == inference.graph.output[0].name:
                value_names[output_name] = 'inference_audio'
            else:
                value_names[output_name] = f'rvc_infer_value/{output_name}'

    for value in inference.graph.input:
        if value.name not in input_names:
            graph.input.append(copy.deepcopy(value))
            input_names.add(value.name)

    for index, source in enumerate(inference.graph.node):
        node = copy.deepcopy(source)
        node.name = f'rvc_infer_node/{source.name or index}'
        for input_index, item in enumerate(node.input):
            node.input[input_index] = renamed_initializers.get(item, value_names.get(item, item))
        for index_out, item in enumerate(node.output):
            node.output[index_out] = value_names.get(item, item)
        graph.node.append(node)

    for value in inference.graph.value_info:
        value_copy = copy.deepcopy(value)
        value_copy.name = value_names.get(value.name, value.name)
        graph.value_info.append(value_copy)
    output = copy.deepcopy(inference.graph.output[0])
    output.name = 'inference_audio'
    graph.output.append(output)

    base_opsets = {item.domain: item.version for item in model.opset_import}
    for item in inference.opset_import:
        if item.domain in base_opsets and base_opsets[item.domain] != item.version:
            raise RuntimeError(f'Incompatible opset for {item.domain}: {base_opsets[item.domain]} vs {item.version}')
        if item.domain not in base_opsets:
            model.opset_import.append(copy.deepcopy(item))

    onnx.checker.check_model(model)
    onnx.save(model, eval_path)


def main():
    root = Path(__file__).resolve().parent
    out = root / 'generator-artifacts'
    model = onnx.load(root / 'g_forward.onnx')
    # Production RVC training updates the prior encoder as well as posterior,
    # flow, and decoder. Never turn an ORT gradient-builder limitation into a
    # frozen branch in the exported training artifact.
    weights = [x.name for x in model.graph.initializer if x.name.startswith('model.')]
    if not any(name.startswith('model.enc_p.') for name in weights):
        raise RuntimeError('Production G graph is missing trainable prior-encoder parameters')
    prior_key = next(name for name in weights if name.startswith('model.enc_p.'))
    print('trainable generator params', len(weights), '(prior encoder included)', flush=True)
    print('generating',len(weights), flush=True)
    make_artifacts(model, weights, out)
    merge_inference_branch(out / 'eval_model.onnx', root / 'g_inference.onnx')
    print('artifacts ready', flush=True)
    options = ort.SessionOptions()
    options.intra_op_num_threads = 4
    options.inter_op_num_threads = 1
    state = CheckpointState.load_checkpoint(out / 'checkpoint')
    module = Module(out / 'training_model.onnx', state, out / 'eval_model.onnx', session_options=options, device='cpu')
    fixture = np.load(root / 'g_batch.npz')
    feeds = [fixture[x] for x in module.input_names()]
    start = time.monotonic()
    loss, audio, mel, kl = module(*feeds)
    for name, got, expected, atol in [('audio',audio,fixture['ref_audio'],8e-5),('mel',mel,fixture['ref_mel'],2e-4),('kl',kl,fixture['ref_kl'],2e-4),('loss',loss,fixture['ref_loss'],3e-4)]:
        error = np.max(np.abs(got-expected))
        print(name, float(error), flush=True)
        np.testing.assert_allclose(got, expected, rtol=3e-3, atol=atol)
    key = 'model.dec.conv_post.weight'
    source_key = 'model.dec.m_source.l_linear.weight'
    grad = state.parameters[key].grad.copy()
    np.testing.assert_allclose(grad, fixture['ref_gradient'], rtol=1e-2, atol=3e-3)
    opt = Optimizer(out/'optimizer_model.onnx',module)
    opt.set_learning_rate(1e-4)
    before=state.parameters[key].data.copy()
    prior_before=state.parameters[prior_key].data.copy()
    source_before=state.parameters[source_key].data.copy()
    opt.step()
    for name in weights:
        assert np.isfinite(state.parameters[name].data).all(), name
    updated=state.parameters[key].data
    assert np.max(np.abs(updated-before))>1e-6
    prior_delta=float(np.max(np.abs(state.parameters[prior_key].data-prior_before)))
    assert prior_delta > 1e-8, (prior_key, prior_delta)
    source_delta=float(np.max(np.abs(state.parameters[source_key].data-source_before)))
    assert source_delta > 1e-8, (source_key, source_delta)
    inference_path = out / 'inference-after-update.onnx'
    module.export_model_for_inferencing(str(inference_path), ['inference_audio'])
    inference = ort.InferenceSession(str(inference_path), sess_options=options, providers=['CPUExecutionProvider'])
    expected_inputs = {'phone', 'phone_lengths', 'pitch', 'pitchf', 'sid', 'rnd'}
    actual_inputs = {item.name for item in inference.get_inputs()}
    if actual_inputs != expected_inputs:
        raise RuntimeError(f'RVC inference inputs mismatch: {actual_inputs} != {expected_inputs}')
    infer_feed = {name: fixture[name] for name in sorted(expected_inputs)}
    exported_audio = inference.run(None, infer_feed)[0]
    expected_audio_length = int(fixture['phone_lengths'][0]) * 400
    if exported_audio.shape != (1, 1, expected_audio_length) or not np.isfinite(exported_audio).all():
        raise RuntimeError(f'RVC inference export returned shape={exported_audio.shape}, '
                           f'finite={np.isfinite(exported_audio).all()}, '
                           f'expected=(1, 1, {expected_audio_length})')
    print('G update/export passed', float(loss), float(mel), float(kl),
          float(np.max(np.abs(updated-before))), 'prior_delta', prior_delta,
          'source_delta', source_delta,
          'inference_shape', tuple(exported_audio.shape), time.monotonic()-start, flush=True)

    # Run the second length only after the baseline gradient and optimizer checks;
    # otherwise its valid gradients would accumulate into the desktop-reference step.
    short = {name: value for name, value in zip(module.input_names(), feeds)}
    short_frames = min(96, int(fixture['lengths'][0]))
    if short_frames <= 32:
        raise RuntimeError(f'fixture too short for dynamic-axis check: {short_frames}')
    for name, axis in [('phone', 1), ('pitch', 1), ('pitchf', 1),
                       ('spec', 2), ('posterior_noise', 2)]:
        short[name] = np.take(short[name], np.arange(short_frames), axis=axis)
    short['lengths'] = np.array([short_frames], dtype=np.int64)
    short['indices'] = np.arange(32, dtype=np.int64)[None, :]
    short_loss = module(*(short[name] for name in module.input_names()))
    if not all(np.isfinite(value).all() for value in short_loss):
        raise RuntimeError('dynamic sequence training graph returned non-finite outputs')
    print('dynamic sequence accepted', short_frames, flush=True)

if __name__ == '__main__':
    main()
