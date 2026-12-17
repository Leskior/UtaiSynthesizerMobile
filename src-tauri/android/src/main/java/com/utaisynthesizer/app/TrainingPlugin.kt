package com.utaisynthesizer.app

import ai.onnxruntime.OrtEnvironment
import ai.onnxruntime.OrtSession
import android.app.Activity
import android.os.Build
import android.util.Log
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import org.utai.rvc.training.RvcTrainingLoop
import java.nio.file.Files
import java.nio.file.Path
import java.nio.file.Paths
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.ThreadFactory
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit

@InvokeArg
internal class OpenRvcTrainingArgs {
    lateinit var gArtifactDir: String
    lateinit var dArtifactDir: String
    lateinit var checkpointDirectory: String
    var learningRateG: Double = 0.0001
    var learningRateD: Double = 0.0001
}

@InvokeArg
internal class TrainRvcStepArgs { lateinit var batchPath: String }

@InvokeArg
internal class ExportRvcGeneratorArgs {
    lateinit var outputPath: String
    lateinit var sidecarJson: String
}

@InvokeArg
internal class CloseRvcTrainingArgs { var saveCheckpoint: Boolean = false }

@TauriPlugin
class TrainingPlugin(private val activity: Activity) : Plugin(activity) {
    @Volatile private var trainingLoop: RvcTrainingLoop? = null
    private val worker = ThreadPoolExecutor(
        1, 1, 0L, TimeUnit.MILLISECONDS, ArrayBlockingQueue(2),
        ThreadFactory { task -> Thread(task, "utai-rvc-training").apply { isDaemon = true } },
        ThreadPoolExecutor.AbortPolicy(),
    )

    @Command
    fun probeRuntime(invoke: Invoke) {
        submit(invoke) {
            val env = OrtEnvironment.getEnvironment()
            JSObject()
                .put("apiVersion", 1)
                .put("ortVersion", env.version)
                .put("runtimeTrainingEnabled", env.isTrainingEnabled)
                .put("preprocessingAvailable", false)
                .put("profiles", app.tauri.plugin.JSArray())
                .put("canTrain", false)
                .put("reasonCode", if (env.isTrainingEnabled) "training_pipeline_unavailable" else "training_api_unavailable")
        }
    }

    /** Opens the production RVC graphs, restoring both optimizer-inclusive checkpoints when present. */
    @Command
    fun openRvcTraining(invoke: Invoke) {
        submit(invoke) {
            requireTrainingApiLevel()
            closeLoop()
            val args = invoke.parseArgs(OpenRvcTrainingArgs::class.java)
            val gDir = ownedPath(args.gArtifactDir, true)
            val dDir = ownedPath(args.dArtifactDir, true)
            require(Files.isDirectory(gDir) && Files.isDirectory(dDir)) { "RVC_GRAPH_DIRECTORY_MISSING" }
            val checkpointDir = ownedPath(args.checkpointDirectory, false)
            Files.createDirectories(checkpointDir)
            val restoredStep = checkpointStep(checkpointDir)
            val gCheckpoint = resolveCheckpoint(checkpointDir, "G", gDir.resolve("checkpoint"))
            val dCheckpoint = resolveCheckpoint(checkpointDir, "D", dDir.resolve("checkpoint"))
            val options = OrtSession.SessionOptions()
            try {
                val env = OrtEnvironment.getEnvironment()
                if (!env.isTrainingEnabled) error("ORT_TRAINING_API_UNAVAILABLE")
                require(env.version.startsWith("1.24.3")) { "RVC_ORT_VERSION_MISMATCH:${env.version}" }
                if (restoredStep > 0L) {
                    require(gCheckpoint != gDir.resolve("checkpoint") && dCheckpoint != dDir.resolve("checkpoint")) {
                        "RVC_CHECKPOINT_PAIR_INCOMPLETE"
                    }
                }
                val bindings = RvcTrainingLoop.Bindings(
                    "audio", "real", "fake", "d_scale", "g_scale",
                    "loss_d", "vjp_fake", "discriminator_vjp", "objective",
                )
                trainingLoop = RvcTrainingLoop(
                    env, options, checkpointDir,
                    gCheckpoint, gDir.resolve("training_model.onnx"), gDir.resolve("eval_model.onnx"),
                    gDir.resolve("optimizer_model.onnx"),
                    dCheckpoint, dDir.resolve("training_model.onnx"), dDir.resolve("eval_model.onnx"),
                    dDir.resolve("optimizer_model.onnx"), bindings,
                    args.learningRateG.toFloat(),
                    args.learningRateD.toFloat(),
                )
                trainingLoop!!.restoreStep(restoredStep)
                trainingLoop!!.setCheckpointEvery(25)
                JSObject().put("opened", true).put("ortVersion", env.version).put("step", restoredStep)
            } finally {
                options.close()
            }
        }
    }

    /** Consumes one Rust-produced RVCT batch and performs exactly one D/G optimizer update. */
    @Command
    fun trainRvcStep(invoke: Invoke) {
        submit(invoke) {
            requireTrainingApiLevel()
            val args = invoke.parseArgs(TrainRvcStepArgs::class.java)
            val batchPath = ownedPath(args.batchPath, true)
            require(Files.isRegularFile(batchPath)) { "RVC_BATCH_FILE_MISSING" }
            val env = OrtEnvironment.getEnvironment()
            val loop = trainingLoop ?: error("RVC_TRAINING_SESSION_NOT_OPEN")
            RvcTrainingLoop.readBatch(env, batchPath).use { batch ->
                val result = loop.step(batch)
                JSObject()
                    .put("step", result.step)
                    .put("discriminatorLoss", result.discriminatorLoss)
                    .put("generatorLoss", result.generatorLoss)
                    .put("elapsedNanos", result.elapsedNanos)
            }
        }
    }

    @Command
    fun exportRvcGenerator(invoke: Invoke) {
        submit(invoke) {
            requireTrainingApiLevel()
            val args = invoke.parseArgs(ExportRvcGeneratorArgs::class.java)
            val output = ownedPath(args.outputPath, false)
            val sidecar = args.sidecarJson
            val loop = trainingLoop ?: error("RVC_TRAINING_SESSION_NOT_OPEN")
            loop.flushCheckpoints()
            loop.exportGeneratorForInference(output, sidecar)
            JSObject().put("exportedPath", output.toString())
        }
    }

    @Command
    fun closeRvcTraining(invoke: Invoke) {
        submit(invoke) {
            val args = invoke.parseArgs(CloseRvcTrainingArgs::class.java)
            try {
                if (args.saveCheckpoint) trainingLoop?.flushCheckpoints()
            } finally {
                closeLoop()
            }
            JSObject().put("closed", true)
        }
    }

    private fun resolveCheckpoint(directory: Path, role: String, initial: Path): Path {
        val manifest = directory.resolve("latest.properties")
        if (!Files.isRegularFile(manifest)) return initial
        val entries = Files.readAllLines(manifest).mapNotNull { line ->
            val split = line.indexOf('=')
            if (split <= 0) null else line.substring(0, split) to line.substring(split + 1)
        }.toMap()
        val name = entries[role] ?: return initial
        require(name == Paths.get(name).fileName.toString()) { "RVC_CHECKPOINT_PATH_INVALID" }
        val checkpoint = directory.resolve(name).normalize()
        require(checkpoint.startsWith(directory) && Files.isRegularFile(checkpoint)) { "RVC_CHECKPOINT_MISSING" }
        return checkpoint
    }

    private fun checkpointStep(directory: Path): Long {
        val manifest = directory.resolve("latest.properties")
        if (!Files.isRegularFile(manifest)) return 0L
        val line = Files.readAllLines(manifest).firstOrNull { it.startsWith("step=") } ?: return 0L
        return line.substringAfter('=').toLongOrNull()?.takeIf { it >= 0L }
            ?: error("RVC_CHECKPOINT_STEP_INVALID")
    }

    private fun ownedPath(raw: String, mustExist: Boolean): Path {
        require(raw.isNotBlank()) { "RVC_PATH_EMPTY" }
        // Rust keeps models and training under <Android dataDir>/data, alongside filesDir.
        val root = activity.dataDir.canonicalFile.toPath()
        val resolved = Paths.get(raw).toAbsolutePath().normalize().toFile().canonicalFile.toPath()
        require(resolved != root && resolved.startsWith(root)) { "RVC_PATH_OUTSIDE_APP_DATA" }
        if (mustExist) require(Files.exists(resolved)) { "RVC_PATH_MISSING" }
        return resolved
    }

    private fun closeLoop() {
        val loop = trainingLoop
        trainingLoop = null
        loop?.close()
    }

    private fun requireTrainingApiLevel() {
        check(Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) { "RVC_TRAINING_REQUIRES_ANDROID_26" }
    }

    private fun submit(invoke: Invoke, action: () -> JSObject) {
        try {
            worker.execute {
                try {
                    invoke.resolve(action())
                } catch (error: LinkageError) {
                    Log.e(TAG, "ORT Training command failed to link", error)
                    invoke.reject("ORT_LINKAGE_ERROR: ${error.message}")
                } catch (error: Exception) {
                    Log.e(TAG, "ORT Training command failed", error)
                    invoke.reject(error.message ?: "RVC_TRAINING_COMMAND_FAILED")
                }
            }
        } catch (_: java.util.concurrent.RejectedExecutionException) {
            invoke.reject("RVC_TRAINING_WORKER_BUSY")
        }
    }

    companion object { private const val TAG = "UtaiTraining" }
}
