package org.utai.rvc.training;

import ai.onnxruntime.OnnxJavaType;
import ai.onnxruntime.OnnxTensor;
import ai.onnxruntime.OnnxTensorLike;
import ai.onnxruntime.OrtEnvironment;
import ai.onnxruntime.OrtException;
import ai.onnxruntime.OrtSession;
import ai.onnxruntime.OrtTrainingSession;
import ai.onnxruntime.OnnxValue;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.EOFException;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.DoubleBuffer;
import java.nio.FloatBuffer;
import java.nio.FloatBuffer;
import java.nio.IntBuffer;
import java.nio.LongBuffer;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Locale;
import java.util.Map;
import java.util.Set;

/**
 * One-step alternating RVC GAN driver for fixed ORT Training artifacts.
 *
 * <p>The driver intentionally does not export or rewrite models. G and D training graphs must
 * expose the inputs and named outputs configured in {@link Bindings}; eval/training graph input
 * order is always obtained from the live OrtTrainingSession and maps are reordered to that order.
 *
 * <p>Expected graph contract:
 * <ol>
 *   <li>G eval produces the generated audio at gAudioOutputName.</li>
 *   <li>D training has inputs for real audio, generated audio, dScale, gScale, and any fixed
 *       conditioning. With dScale=1,gScale=0 its configured dLossOutputName is optimized.</li>
 *   <li>With dScale=0,gScale=1, the same D graph emits dAudioVjpOutputName, the gradient of its
 *       generator-side objective with respect to generated audio. Do not call D optimizerStep for
 *       this second pass.</li>
 *   <li>G training accepts the D VJP at gAudioVjpInputName and emits gLossOutputName, which is
 *       optimized with G's own optimizer.</li>
 * </ol>
 *
 * <p>Each graph artifact must implement the reductions, detach boundaries, and loss scaling
 * described above. In particular, an ORT generated training graph is not assumed to provide a
 * working gradient for every RVC operator. A common ORT Training CPU limitation is
 * ConvTransposeGrad; this driver surfaces that exception and never falls back silently.
 */
public final class RvcTrainingLoop implements AutoCloseable {
    // test_alternation.py writes 0x52564354 using little-endian packing, so the
    // reader's little-endian int is the same value (file bytes are "TCVR").
    private static final int BATCH_MAGIC = 0x52564354;
    private static final int BATCH_VERSION = 1;
    private static final int MAX_TENSORS = 4096;
    private static final int MAX_RANK = 16;
    private static final int MAX_NAME_BYTES = 4096;
    private static final long MAX_TENSOR_BYTES = 1L << 31;

    /** Names that connect separately-exported G and D training/evaluation graphs. */
    public static final class Bindings {
        public final String gAudioOutputName;
        public final String dRealAudioInputName;
        public final String dGeneratedAudioInputName;
        public final String dScaleInputName;
        public final String gScaleInputName;
        public final String dLossOutputName;
        public final String dAudioVjpOutputName;
        public final String gAudioVjpInputName;
        public final String gLossOutputName;

        public Bindings(String gAudioOutputName,
                        String dRealAudioInputName,
                        String dGeneratedAudioInputName,
                        String dScaleInputName,
                        String gScaleInputName,
                        String dLossOutputName,
                        String dAudioVjpOutputName,
                        String gAudioVjpInputName,
                        String gLossOutputName) {
            this.gAudioOutputName = required(gAudioOutputName, "gAudioOutputName");
            this.dRealAudioInputName = required(dRealAudioInputName, "dRealAudioInputName");
            this.dGeneratedAudioInputName = required(dGeneratedAudioInputName, "dGeneratedAudioInputName");
            this.dScaleInputName = required(dScaleInputName, "dScaleInputName");
            this.gScaleInputName = required(gScaleInputName, "gScaleInputName");
            this.dLossOutputName = required(dLossOutputName, "dLossOutputName");
            this.dAudioVjpOutputName = required(dAudioVjpOutputName, "dAudioVjpOutputName");
            this.gAudioVjpInputName = required(gAudioVjpInputName, "gAudioVjpInputName");
            this.gLossOutputName = required(gLossOutputName, "gLossOutputName");
        }
    }

    /** Input tensors from batch.bin, split by their graph role. Owns and closes the tensors. */
    public static final class Batch implements AutoCloseable {
        public final Map<String, OnnxTensor> gEval;
        public final Map<String, OnnxTensor> gTrain;
        public final Map<String, OnnxTensor> dTrain;
        private final Map<String, OnnxTensor> all;

        private Batch(Map<String, OnnxTensor> tensors) {
            all = tensors;
            gEval = roleView(tensors, "geval/");
            gTrain = roleView(tensors, "gtrain/");
            dTrain = roleView(tensors, "dtrain/");
        }

        @Override public void close() {
            for (OnnxTensor tensor : all.values()) tensor.close();
            all.clear();
        }
    }

    public static final class StepResult {
        public final long step;
        public final double discriminatorLoss;
        public final double generatorLoss;
        public final long elapsedNanos;

        private StepResult(long step, double discriminatorLoss, double generatorLoss, long elapsedNanos) {
            this.step = step;
            this.discriminatorLoss = discriminatorLoss;
            this.generatorLoss = generatorLoss;
            this.elapsedNanos = elapsedNanos;
        }

        @Override public String toString() {
            return String.format(Locale.ROOT,
                    "step=%d d_loss=%.7g g_loss=%.7g elapsed_ms=%.3f",
                    step, discriminatorLoss, generatorLoss, elapsedNanos / 1_000_000.0);
        }
    }

    private final OrtEnvironment environment;
    private final OrtTrainingSession generator;
    private final OrtTrainingSession discriminator;
    private final Bindings bindings;
    private final Path checkpointDirectory;
    private final float learningRateG;
    private final float learningRateD;
    private long step;
    private long lastCheckpointStep;
    private int checkpointEvery = 1;
    private boolean closed;

    public RvcTrainingLoop(OrtEnvironment environment,
                          OrtSession.SessionOptions sessionOptions,
                          Path checkpointDirectory,
                          Path gCheckpoint,
                          Path gTrainingModel,
                          Path gEvalModel,
                          Path gOptimizerModel,
                          Path dCheckpoint,
                          Path dTrainingModel,
                          Path dEvalModel,
                          Path dOptimizerModel,
                          Bindings bindings,
                          float learningRateG,
                          float learningRateD) throws OrtException, IOException {
        if (environment == null || sessionOptions == null || bindings == null) {
            throw new IllegalArgumentException("environment, sessionOptions and bindings are required");
        }
        if (!environment.isTrainingEnabled()) {
            throw new IllegalStateException("This ONNX Runtime build has no Training API");
        }
        if (!(learningRateG > 0.0f) || !(learningRateD > 0.0f)) {
            throw new IllegalArgumentException("Both learning rates must be finite and positive");
        }
        this.environment = environment;
        this.bindings = bindings;
        this.checkpointDirectory = checkpointDirectory;
        this.learningRateG = learningRateG;
        this.learningRateD = learningRateD;
        Files.createDirectories(checkpointDirectory);
        OrtTrainingSession newG = null;
        OrtTrainingSession newD = null;
        try {
            newG = environment.createTrainingSession(gCheckpoint.toString(), gTrainingModel.toString(),
                    gEvalModel.toString(), gOptimizerModel.toString(), sessionOptions);
            newD = environment.createTrainingSession(dCheckpoint.toString(), dTrainingModel.toString(),
                    dEvalModel.toString(), dOptimizerModel.toString(), sessionOptions);
            newG.setLearningRate(learningRateG);
            newD.setLearningRate(learningRateD);
            requireGraphNames(newG.getEvalOutputNames(), bindings.gAudioOutputName, "G eval audio output");
            if (newD.getEvalOutputNames().isEmpty()) {
                throw new IllegalArgumentException("D eval graph exposes no outputs");
            }
            requireGraphNames(newD.getTrainInputNames(), bindings.dRealAudioInputName, "D real-audio input");
            requireGraphNames(newD.getTrainInputNames(), bindings.dGeneratedAudioInputName, "D generated-audio input");
            requireGraphNames(newD.getTrainInputNames(), bindings.dScaleInputName, "D loss-scale input");
            requireGraphNames(newD.getTrainInputNames(), bindings.gScaleInputName, "G loss-scale input");
            requireGraphNames(newD.getTrainOutputNames(), bindings.dLossOutputName, "D loss output");
            requireGraphNames(newD.getTrainOutputNames(), bindings.dAudioVjpOutputName, "D audio VJP output");
            requireGraphNames(newG.getTrainInputNames(), bindings.gAudioVjpInputName, "G audio-VJP input");
            requireGraphNames(newG.getTrainOutputNames(), bindings.gLossOutputName, "G loss output");
            generator = newG;
            discriminator = newD;
            System.out.println("RVC_ORT_GRAPHS G.eval.inputs=" + generator.getEvalInputNames()
                    + " G.eval.outputs=" + generator.getEvalOutputNames()
                    + " G.train.inputs=" + generator.getTrainInputNames()
                    + " G.train.outputs=" + generator.getTrainOutputNames());
            System.out.println("RVC_ORT_GRAPHS D.eval.inputs=" + discriminator.getEvalInputNames()
                    + " D.eval.outputs=" + discriminator.getEvalOutputNames()
                    + " D.train.inputs=" + discriminator.getTrainInputNames()
                    + " D.train.outputs=" + discriminator.getTrainOutputNames());
        } catch (OrtException | RuntimeException | Error error) {
            if (newD != null) newD.close();
            if (newG != null) newG.close();
            throw error;
        }
    }

    /**
     * Runs one alternating D/G update from one fixed batch.
     *
     * <p>The D graph computes its discriminator update first. Its gradient buffers are then reset;
     * the second D pass contributes only a VJP for G, and is deliberately not optimizer-stepped.
     * Both results remain owned until every downstream input consumer completes.
     */
    public synchronized StepResult step(Batch batch) throws OrtException, IOException {
        ensureOpen();
        if (batch == null) throw new IllegalArgumentException("batch is null");
        long started = System.nanoTime();
        OrtSession.Result generated = null;
        OrtSession.Result dUpdate = null;
        OrtSession.Result dVjp = null;
        OrtSession.Result gUpdate = null;
        OnnxTensor one = scalarTensor(environment, 1.0f);
        OnnxTensor zero = scalarTensor(environment, 0.0f);
        OnnxTensor waveformZero = zerosLike(environment,
                requiredBatchTensor(batch.dTrain, bindings.dRealAudioInputName, "D real audio"));
        try {
            Map<String, OnnxTensorLike> evalFeeds = new LinkedHashMap<>(batch.gEval);
            // RVCT stores a placeholder VJP for every G role, including eval. Replace
            // that serialized zero with this session-owned zero tensor instead of
            // treating the expected placeholder as a duplicate input.
            evalFeeds.put(bindings.gAudioVjpInputName, waveformZero);
            Map<String, OnnxTensorLike> gEvalFeeds = checkedInputs(generator.getEvalInputNames(), evalFeeds, "G eval");
            generated = generator.evalStep(gEvalFeeds);
            OnnxValueRef generatedAudio = output(generated, bindings.gAudioOutputName, "G generated audio");

            Map<String, OnnxTensorLike> dFeeds = new LinkedHashMap<>();
            dFeeds.putAll(batch.dTrain);
            requiredBatchTensor(batch.dTrain, bindings.dRealAudioInputName, "D real audio");
            if (dFeeds.containsKey(bindings.dGeneratedAudioInputName)
                    || dFeeds.containsKey(bindings.dScaleInputName)
                    || dFeeds.containsKey(bindings.gScaleInputName)) {
                throw new IllegalArgumentException("dtrain batch must omit loop-reserved fake-audio and scale inputs");
            }
            dFeeds.put(bindings.dGeneratedAudioInputName, generatedAudio.tensor);
            dFeeds.put(bindings.dScaleInputName, one);
            dFeeds.put(bindings.gScaleInputName, zero);

            discriminator.lazyResetGrad();
            dUpdate = discriminator.trainStep(orderedInputs(discriminator.getTrainInputNames(), dFeeds, "D update"));
            double discriminatorLoss = scalarOutput(dUpdate, bindings.dLossOutputName);
            discriminator.optimizerStep();
            dUpdate.close();
            dUpdate = null;

            // Re-run D with the just-updated weights. This pass forms only d(loss_G)/d(audio).
            discriminator.lazyResetGrad();
            Map<String, OnnxTensorLike> vjpFeeds = new LinkedHashMap<>(dFeeds);
            vjpFeeds.put(bindings.dScaleInputName, zero);
            vjpFeeds.put(bindings.gScaleInputName, one);
            vjpFeeds = orderedInputs(discriminator.getTrainInputNames(), vjpFeeds, "D generator-VJP");
            dVjp = discriminator.trainStep(vjpFeeds);
            OnnxValueRef audioVjp = output(dVjp, bindings.dAudioVjpOutputName, "D audio VJP");

            Map<String, OnnxTensorLike> gFeeds = new LinkedHashMap<>();
            gFeeds.putAll(batch.gTrain);
            // The serialized batch may carry a placeholder VJP for eval; replace it with the
            // just-computed D gradient rather than rejecting the reserved loop input.
            gFeeds.put(bindings.gAudioVjpInputName, audioVjp.tensor);
            gFeeds = orderedInputs(generator.getTrainInputNames(), gFeeds, "G update");
            generator.lazyResetGrad();
            gUpdate = generator.trainStep(gFeeds);
            double generatorLoss = scalarOutput(gUpdate, bindings.gLossOutputName);
            generator.optimizerStep();

            // The second D pass is intentionally not stepped; clear its unused gradients before
            // serializing the next resumable state.
            discriminator.lazyResetGrad();
            step++;
            if (step % checkpointEvery == 0) saveCheckpoints();
            long elapsed = System.nanoTime() - started;
            StepResult result = new StepResult(step, discriminatorLoss, generatorLoss, elapsed);
            System.out.println("RVC_ORT_TRAIN " + result);
            return result;
        } finally {
            if (gUpdate != null) gUpdate.close();
            if (dVjp != null) dVjp.close();
            if (dUpdate != null) dUpdate.close();
            if (generated != null) generated.close();
            one.close();
            zero.close();
            waveformZero.close();
        }
    }

    private static OnnxTensor zerosLike(OrtEnvironment environment, OnnxTensor reference) throws OrtException {
        long[] shape = reference.getInfo().getShape();
        long count = 1;
        for (long dimension : shape) count = Math.multiplyExact(count, dimension);
        if (count > Integer.MAX_VALUE) throw new IllegalArgumentException("Zero tensor is too large: " + count);
        return OnnxTensor.createTensor(environment, FloatBuffer.allocate((int) count), shape);
    }

    /** Save the two optimizer-inclusive states. A manifest is committed only after both files. */
    public synchronized void saveCheckpoints() throws OrtException, IOException {
        ensureOpen();
        Path g = checkpointDirectory.resolve(String.format(Locale.ROOT, "G_%08d.ckpt", step));
        Path d = checkpointDirectory.resolve(String.format(Locale.ROOT, "D_%08d.ckpt", step));
        generator.saveCheckpoint(g, true);
        discriminator.saveCheckpoint(d, true);
        Path manifest = checkpointDirectory.resolve("latest.properties");
        Path temporary = checkpointDirectory.resolve("latest.properties.part");
        try (BufferedOutputStream out = new BufferedOutputStream(Files.newOutputStream(temporary))) {
            out.write(("step=" + step + "\nG=" + g.getFileName() + "\nD=" + d.getFileName() + "\n")
                    .getBytes(java.nio.charset.StandardCharsets.UTF_8));
        }
        try {
            Files.move(temporary, manifest, java.nio.file.StandardCopyOption.REPLACE_EXISTING,
                    java.nio.file.StandardCopyOption.ATOMIC_MOVE);
        } catch (java.nio.file.AtomicMoveNotSupportedException ignored) {
            Files.move(temporary, manifest, java.nio.file.StandardCopyOption.REPLACE_EXISTING);
        }
        lastCheckpointStep = step;
    }

    /** Restore the committed step count after loading its paired optimizer checkpoints. */
    public synchronized void restoreStep(long restoredStep) {
        ensureOpen();
        if (restoredStep < 0 || step != 0) throw new IllegalArgumentException("Invalid restored step");
        step = restoredStep;
        lastCheckpointStep = restoredStep;
    }

    /** Bound flash writes on-device; the worker flushes on a clean stop or before export. */
    public synchronized void setCheckpointEvery(int interval) {
        ensureOpen();
        if (interval < 1) throw new IllegalArgumentException("Checkpoint interval must be positive");
        checkpointEvery = interval;
    }

    /** Persist the final paired G/D optimizer states before inference export. */
    public synchronized void flushCheckpoints() throws OrtException, IOException {
        ensureOpen();
        if (step > lastCheckpointStep) saveCheckpoints();
    }

    /** Export the updated G parameters as the standard RVC inference graph. */
    public synchronized void exportGeneratorForInference(Path onnxPath, String sidecarJson)
            throws OrtException, IOException {
        ensureOpen();
        if (onnxPath == null || onnxPath.getFileName() == null
                || !onnxPath.getFileName().toString().endsWith(".onnx")) {
            throw new IllegalArgumentException("Inference export path must end in .onnx");
        }
        if (sidecarJson == null || sidecarJson.trim().isEmpty()) {
            throw new IllegalArgumentException("RVC inference sidecar JSON is required");
        }
        Path parent = onnxPath.toAbsolutePath().getParent();
        if (parent == null) throw new IllegalArgumentException("Inference export parent is required");
        Files.createDirectories(parent);
        Path modelPart = onnxPath.resolveSibling(onnxPath.getFileName() + ".part");
        Path sidecar = onnxPath.resolveSibling(onnxPath.getFileName().toString().replaceFirst("\\.onnx$", ".json"));
        Path sidecarPart = sidecar.resolveSibling(sidecar.getFileName() + ".part");
        Files.deleteIfExists(modelPart);
        Files.deleteIfExists(sidecarPart);
        try {
            generator.exportModelForInference(modelPart, new String[] {"inference_audio"});
            Files.write(sidecarPart, sidecarJson.getBytes(java.nio.charset.StandardCharsets.UTF_8));
            moveAtomically(modelPart, onnxPath);
            try {
                moveAtomically(sidecarPart, sidecar);
            } catch (IOException sidecarError) {
                Files.deleteIfExists(onnxPath);
                throw sidecarError;
            }
        } finally {
            Files.deleteIfExists(modelPart);
            Files.deleteIfExists(sidecarPart);
        }
    }

    private static void moveAtomically(Path source, Path destination) throws IOException {
        try {
            Files.move(source, destination, java.nio.file.StandardCopyOption.REPLACE_EXISTING,
                    java.nio.file.StandardCopyOption.ATOMIC_MOVE);
        } catch (java.nio.file.AtomicMoveNotSupportedException ignored) {
            Files.move(source, destination, java.nio.file.StandardCopyOption.REPLACE_EXISTING);
        }
    }

    @Override public synchronized void close() {
        if (closed) return;
        closed = true;
        try {
            discriminator.close();
        } finally {
            generator.close();
        }
    }

    private void ensureOpen() {
        if (closed) throw new IllegalStateException("RVC training loop is closed");
    }

    private static String required(String value, String key) {
        if (value == null || value.trim().isEmpty()) throw new IllegalArgumentException(key + " is required");
        return value;
    }

    private static void requireGraphNames(Set<String> names, String required, String description) {
        if (!names.contains(required)) {
            throw new IllegalArgumentException(description + " '" + required + "' not in graph names " + names);
        }
    }

    private static Map<String, OnnxTensorLike> checkedInputs(Set<String> expected,
                                                              Map<String, ? extends OnnxTensorLike> actual,
                                                              String label) {
        return orderedInputs(expected, actual, label);
    }

    /** Map insertion order follows the API's discovered graph input-name order. */
    private static Map<String, OnnxTensorLike> orderedInputs(Set<String> expected,
                                                               Map<String, ? extends OnnxTensorLike> actual,
                                                               String label) {
        Set<String> missing = new HashSet<>(expected);
        missing.removeAll(actual.keySet());
        Set<String> extra = new HashSet<>(actual.keySet());
        extra.removeAll(expected);
        if (!missing.isEmpty() || !extra.isEmpty()) {
            throw new IllegalArgumentException(label + " input mismatch; missing=" + missing + " extra=" + extra
                    + " expected_order=" + expected);
        }
        Map<String, OnnxTensorLike> ordered = new LinkedHashMap<>();
        for (String name : expected) ordered.put(name, actual.get(name));
        return ordered;
    }

    private static void putUnique(Map<String, OnnxTensorLike> into, String name, OnnxTensorLike value) {
        if (into.containsKey(name)) throw new IllegalArgumentException("Batch must not supply reserved input '" + name + "'");
        into.put(name, value);
    }

    private static OnnxTensor requiredBatchTensor(Map<String, OnnxTensor> batch, String name, String description) {
        OnnxTensor value = batch.get(name);
        if (value == null) throw new IllegalArgumentException("Missing " + description + " tensor '" + name + "'");
        return value;
    }

    private static final class OnnxValueRef {
        final OnnxTensorLike tensor;
        OnnxValueRef(OnnxTensorLike tensor) { this.tensor = tensor; }
    }

    private static OnnxValueRef output(OrtSession.Result result, String name, String description) throws OrtException {
        java.util.Optional<OnnxValue> value = result.get(name);
        if (!value.isPresent()) throw new IllegalStateException(description + " '" + name + "' absent from outputs " + result);
        if (!(value.get() instanceof OnnxTensor)) {
            throw new IllegalStateException(description + " '" + name + "' is not a tensor: " + value.get().getType());
        }
        return new OnnxValueRef((OnnxTensor) value.get());
    }

    private static double scalarOutput(OrtSession.Result result, String name) throws OrtException {
        OnnxValueRef value = output(result, name, "scalar loss");
        OnnxTensor tensor = (OnnxTensor) value.tensor;
        if (tensor.getFloatBuffer().remaining() == 0) throw new IllegalStateException("Empty loss output '" + name + "'");
        float scalar = tensor.getFloatBuffer().get(0);
        if (!Float.isFinite(scalar)) throw new ArithmeticException("Non-finite loss " + name + "=" + scalar);
        return scalar;
    }

    private static OnnxTensor scalarTensor(OrtEnvironment environment, float value) throws OrtException {
        ByteBuffer buffer = ByteBuffer.allocateDirect(Float.BYTES).order(ByteOrder.nativeOrder());
        buffer.putFloat(value).flip();
        return OnnxTensor.createTensor(environment, buffer, new long[0], OnnxJavaType.FLOAT);
    }

    private static Map<String, OnnxTensor> roleView(Map<String, OnnxTensor> all, String prefix) {
        Map<String, OnnxTensor> result = new LinkedHashMap<>();
        for (Map.Entry<String, OnnxTensor> entry : all.entrySet()) {
            if (entry.getKey().startsWith(prefix)) {
                String name = entry.getKey().substring(prefix.length());
                if (name.isEmpty() || result.put(name, entry.getValue()) != null) {
                    throw new IllegalArgumentException("Empty/duplicate tensor name under " + prefix);
                }
            }
        }
        return result;
    }

    /**
     * Read self-describing little-endian RVCT batch data.
     *
     * <pre>
     * int32 magic = 0x52564354; // bytes "RVCT"
     * int32 version = 1
     * int32 tensorCount
     * repeat tensorCount:
     *   int32 UTF8NameLength; byte[nameLength] name
     *   int32 typeCode: 1=float32, 2=float64, 3=int32, 4=int64, 5=bool bytes
     *   int32 rank; int64[rank] dimensions
     *   int64 dataByteLength; byte[dataByteLength] C-order tensor payload, little-endian
     * </pre>
     *
     * <p>Name every tensor as "geval/&lt;graphInput&gt;", "gtrain/&lt;graphInput&gt;", or
     * "dtrain/&lt;graphInput&gt;". The suffix is the exact ONNX graph input name. Put true audio and
     * D conditioning such as IDs/F0 in dtrain; reserve D real/fake audio, dScale and gScale names
     * from Bindings for loop injection. Include other generator training inputs in gtrain. If an
     * input serves both G eval and training, write two role-prefixed entries with the same data.
     * Every graph input must have exactly one entry in the required role view.
     *
     * <p>Payload widths are respectively 4, 8, 4, 8, and 1 byte. Bool payload bytes must be 0 or 1.
     */
    public static Batch readBatch(OrtEnvironment environment, Path file) throws IOException, OrtException {
        Map<String, OnnxTensor> tensors = new LinkedHashMap<>();
        try (DataInputStream in = new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))) {
            int magic = readIntLE(in);
            if (magic != BATCH_MAGIC) throw new IOException("Bad batch magic: 0x" + Integer.toHexString(magic));
            int version = readIntLE(in);
            if (version != BATCH_VERSION) throw new IOException("Unsupported RVCT version " + version);
            int count = readIntLE(in);
            if (count < 1 || count > MAX_TENSORS) throw new IOException("Invalid tensor count " + count);
            for (int i = 0; i < count; i++) {
                int nameBytes = readIntLE(in);
                if (nameBytes < 1 || nameBytes > MAX_NAME_BYTES) throw new IOException("Invalid name byte length");
                byte[] encodedName = new byte[nameBytes];
                in.readFully(encodedName);
                String name = new String(encodedName, java.nio.charset.StandardCharsets.UTF_8);
                int typeCode = readIntLE(in);
                int rank = readIntLE(in);
                if (rank < 0 || rank > MAX_RANK) throw new IOException("Invalid rank for " + name);
                long[] shape = new long[rank];
                long elements = 1;
                for (int axis = 0; axis < rank; axis++) {
                    shape[axis] = readLongLE(in);
                    if (shape[axis] < 0) throw new IOException("Negative dimension in " + name);
                    elements = Math.multiplyExact(elements, shape[axis]);
                }
                int width = typeWidth(typeCode);
                long byteLength = readLongLE(in);
                long expected = Math.multiplyExact(elements, width);
                if (byteLength != expected || byteLength > MAX_TENSOR_BYTES || byteLength > Integer.MAX_VALUE) {
                    throw new IOException("Invalid payload length for " + name + ": got=" + byteLength + " expected=" + expected);
                }
                ByteBuffer payload = ByteBuffer.allocateDirect((int) byteLength).order(ByteOrder.LITTLE_ENDIAN);
                byte[] chunk = new byte[Math.min(64 * 1024, Math.max(1, (int) byteLength))];
                long remaining = byteLength;
                while (remaining > 0) {
                    int n = (int) Math.min(remaining, chunk.length);
                    in.readFully(chunk, 0, n);
                    payload.put(chunk, 0, n);
                    remaining -= n;
                }
                payload.flip();
                OnnxTensor tensor = createTensor(environment, payload, shape, typeCode);
                if (tensors.put(name, tensor) != null) {
                    tensor.close();
                    throw new IOException("Duplicate tensor name " + name);
                }
            }
            if (in.read() != -1) throw new IOException("Trailing bytes after RVCT tensors");
            return new Batch(tensors);
        } catch (Throwable error) {
            for (OnnxTensor tensor : tensors.values()) tensor.close();
            if (error instanceof IOException) throw (IOException) error;
            if (error instanceof OrtException) throw (OrtException) error;
            if (error instanceof ArithmeticException) throw new IOException("Tensor shape overflows", error);
            if (error instanceof RuntimeException) throw (RuntimeException) error;
            throw new IOException("Unable to read RVCT batch", error);
        }
    }

    private static OnnxTensor createTensor(OrtEnvironment env, ByteBuffer payload, long[] shape, int typeCode)
            throws OrtException, IOException {
        switch (typeCode) {
            case 1: return OnnxTensor.createTensor(env, payload.asFloatBuffer(), shape);
            case 2: return OnnxTensor.createTensor(env, payload.asDoubleBuffer(), shape);
            case 3: return OnnxTensor.createTensor(env, payload.asIntBuffer(), shape);
            case 4: return OnnxTensor.createTensor(env, payload.asLongBuffer(), shape);
            case 5:
                for (int i = 0; i < payload.limit(); i++) {
                    byte v = payload.get(i);
                    if (v != 0 && v != 1) throw new IOException("Bool byte must be zero/one");
                }
                return OnnxTensor.createTensor(env, payload, shape, OnnxJavaType.BOOL);
            default: throw new IOException("Unsupported RVCT type code " + typeCode);
        }
    }

    private static int typeWidth(int typeCode) throws IOException {
        switch (typeCode) {
            case 1: case 3: return 4;
            case 2: case 4: return 8;
            case 5: return 1;
            default: throw new IOException("Unsupported RVCT type code " + typeCode);
        }
    }

    private static int readIntLE(DataInputStream in) throws IOException {
        int b0 = in.readUnsignedByte();
        int b1 = in.readUnsignedByte();
        int b2 = in.readUnsignedByte();
        int b3 = in.readUnsignedByte();
        return b0 | (b1 << 8) | (b2 << 16) | (b3 << 24);
    }

    private static long readLongLE(DataInputStream in) throws IOException {
        return ((long) readIntLE(in) & 0xffffffffL) | (((long) readIntLE(in)) << 32);
    }
}
