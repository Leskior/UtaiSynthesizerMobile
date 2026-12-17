package com.utaisynthesizer.app

import android.app.Activity
import android.app.ActivityManager
import android.content.Context
import android.os.Build
import android.util.Base64
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import androidx.activity.result.ActivityResult
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File

@InvokeArg
class PickArgs {
    var mode: String = "open"
    var multiple: Boolean = false
    var name: String = ""
    var extensions: Array<String> = emptyArray()
}

@InvokeArg
class DocumentArgs {
    lateinit var uri: String
    var files: Array<String> = emptyArray()
}

@InvokeArg
class ExternalUrlArgs {
    lateinit var url: String
}

@InvokeArg
class VocalRenderServiceArgs {
    lateinit var token: String
}

@TauriPlugin
class FilesPlugin(private val activity: Activity) : Plugin(activity) {
    private val resolver get() = activity.contentResolver

    @Command
    fun beginVocalRender(invoke: Invoke) {
        val token = invoke.parseArgs(VocalRenderServiceArgs::class.java).token
        activity.runOnUiThread {
            RenderForegroundService.begin(activity.applicationContext, token, invoke)
        }
    }

    @Command
    fun endVocalRender(invoke: Invoke) {
        val token = invoke.parseArgs(VocalRenderServiceArgs::class.java).token
        activity.runOnUiThread {
            RenderForegroundService.end(token)
            invoke.resolve()
        }
    }

    /** Hand web links to Android's browser/app resolver instead of a desktop shell command. */
    @Command
    fun openExternalUrl(invoke: Invoke) {
        try {
            val uri = Uri.parse(invoke.parseArgs(ExternalUrlArgs::class.java).url)
            require((uri.scheme == "https" || uri.scheme == "http") && !uri.host.isNullOrBlank()) {
                "Only absolute HTTP(S) links are supported"
            }
            activity.runOnUiThread {
                try {
                    activity.startActivity(Intent(Intent.ACTION_VIEW, uri).apply {
                        addCategory(Intent.CATEGORY_BROWSABLE)
                    })
                    invoke.resolve()
                } catch (e: Exception) {
                    invoke.reject(e.message ?: "Cannot open link in another app")
                }
            }
        } catch (e: Exception) {
            invoke.reject(e.message ?: "Invalid web link")
        }
    }

    /** Own-process exit evidence is available without ADB on Android 11+; older versions keep logs. */
    @Command
    fun diagnostics(invoke: Invoke) {
        try {
            val info = JSObject().put("sdk", Build.VERSION.SDK_INT)
                .put("release", Build.VERSION.RELEASE).put("brand", Build.BRAND)
                .put("model", Build.MODEL).put("abis", JSArray().apply { Build.SUPPORTED_ABIS.forEach { put(it) } })
            val exits = JSArray()
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                val manager = activity.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
                for (exit in manager.getHistoricalProcessExitReasons(activity.packageName, 0, 3)) {
                    val item = JSObject().put("timestamp", exit.timestamp).put("pid", exit.pid)
                        .put("reason", exit.reason).put("status", exit.status)
                        .put("description", exit.description).put("importance", exit.importance)
                        .put("pssKb", exit.pss).put("rssKb", exit.rss)
                    try {
                        exit.traceInputStream?.use { stream ->
                            // Native traces may be protobuf, not text. Keep the original bytes in the ZIP.
                            val output = java.io.ByteArrayOutputStream()
                            val buffer = ByteArray(8192)
                            while (output.size() < 256 * 1024) {
                                val count = stream.read(buffer, 0, minOf(buffer.size, 256 * 1024 - output.size()))
                                if (count <= 0) break
                                output.write(buffer, 0, count)
                            }
                            val bytes = output.toByteArray()
                            item.put("traceBase64", Base64.encodeToString(bytes, Base64.NO_WRAP))
                            item.put("traceLimitBytes", 256 * 1024)
                        }
                    } catch (e: Exception) { item.put("traceError", e.message) }
                    exits.put(item)
                }
            }
            invoke.resolve(info.put("processExitsSupported", Build.VERSION.SDK_INT >= Build.VERSION_CODES.R).put("exits", exits))
        } catch (e: Exception) { invoke.reject(e.message ?: "Cannot read process diagnostics") }
    }

    private fun mime(name: String): String =
        MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase())
            ?: "application/octet-stream"

    private fun displayName(uri: Uri): String {
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
            if (it.moveToFirst()) return it.getString(0) ?: "document"
        }
        return uri.lastPathSegment?.substringAfterLast('/') ?: "document"
    }

    @Command
    fun pick(invoke: Invoke) {
        try {
            val args = invoke.parseArgs(PickArgs::class.java)
            val intent = when (args.mode) {
                "tree" -> Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)
                "save" -> Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
                    addCategory(Intent.CATEGORY_OPENABLE)
                    type = mime(args.name)
                    putExtra(Intent.EXTRA_TITLE, args.name)
                }
                "open" -> Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                    addCategory(Intent.CATEGORY_OPENABLE)
                    type = "*/*"
                    putExtra(Intent.EXTRA_ALLOW_MULTIPLE, args.multiple)
                    // Unknown custom extensions must remain selectable (USP/ONNX/NPY/YAML).
                    val types = args.extensions.map { mime("file.$it") }.distinct()
                    if (types.isNotEmpty() && "application/octet-stream" !in types && "*" !in args.extensions)
                        putExtra(Intent.EXTRA_MIME_TYPES, types.toTypedArray())
                }
                else -> throw IllegalArgumentException("Unknown picker mode")
            }
            intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or
                Intent.FLAG_GRANT_WRITE_URI_PERMISSION or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
            if (args.mode == "tree") intent.addFlags(Intent.FLAG_GRANT_PREFIX_URI_PERMISSION)
            startActivityForResult(invoke, intent, "picked")
        } catch (e: Exception) { invoke.reject(e.message ?: "Cannot open document picker") }
    }

    @ActivityCallback
    fun picked(invoke: Invoke, result: ActivityResult) {
        if (result.resultCode == Activity.RESULT_CANCELED) {
            invoke.resolve(JSObject().put("files", JSArray()))
            return
        }
        if (result.resultCode != Activity.RESULT_OK) {
            invoke.reject("Document picker failed")
            return
        }
        try {
            val intent = result.data ?: throw IllegalStateException("No picker result")
            val uris = mutableListOf<Uri>()
            intent.clipData?.let { clip -> for (i in 0 until clip.itemCount) uris.add(clip.getItemAt(i).uri) }
            if (uris.isEmpty()) intent.data?.let { uris.add(it) }
            val flags = intent.flags and (Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
            val files = JSArray()
            for (uri in uris.distinct()) {
                // Some providers only grant temporary access. Record that fact instead of failing imports.
                var persisted = false
                try { resolver.takePersistableUriPermission(uri, flags); persisted = true }
                catch (_: SecurityException) { }
                val name = if (DocumentsContract.isTreeUri(uri)) {
                    val doc = DocumentsContract.buildDocumentUriUsingTree(uri, DocumentsContract.getTreeDocumentId(uri))
                    displayName(doc)
                } else displayName(uri)
                files.put(JSObject().put("uri", uri.toString()).put("name", name).put("persisted", persisted))
            }
            invoke.resolve(JSObject().put("files", files))
        } catch (e: Exception) { invoke.reject(e.message ?: "Cannot read selected document") }
    }

    @Command
    fun info(invoke: Invoke) {
        try {
            val uri = Uri.parse(invoke.parseArgs(DocumentArgs::class.java).uri)
            var exists = false
            var writable = false
            var name = ""
            // Ordinary media providers may not expose DocumentsContract's flags column.
            resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                if (it.moveToFirst()) { exists = true; name = it.getString(0) ?: "document" }
            }
            val granted = activity.checkUriPermission(uri, android.os.Process.myPid(), android.os.Process.myUid(),
                Intent.FLAG_GRANT_WRITE_URI_PERMISSION) == android.content.pm.PackageManager.PERMISSION_GRANTED
            writable = exists && granted
            if (exists && DocumentsContract.isDocumentUri(activity, uri)) {
                try {
                    resolver.query(uri, arrayOf(DocumentsContract.Document.COLUMN_FLAGS), null, null, null)?.use {
                        if (it.moveToFirst()) writable = writable &&
                            (it.getInt(0) and DocumentsContract.Document.FLAG_SUPPORTS_WRITE != 0)
                    }
                } catch (_: Exception) { /* Fall back to the actual URI grant; never truncate to probe. */ }
            }
            invoke.resolve(JSObject().put("exists", exists).put("name", name).put("writable", writable))
        } catch (_: Exception) {
            invoke.resolve(JSObject().put("exists", false).put("name", "").put("writable", false))
        }
    }

    @Command
    fun writeFiles(invoke: Invoke) {
        // File I/O must not block the Android main thread while copying large model assets.
        Thread {
            try {
                val args = invoke.parseArgs(DocumentArgs::class.java)
                val tree = Uri.parse(args.uri)
                require(DocumentsContract.isTreeUri(tree)) { "Expected a document tree" }
                val parent = DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
                val sources = args.files.map { File(it).canonicalFile }
                val privateRoot = activity.applicationInfo.dataDir.let { File(it).canonicalFile }
                require(sources.all { it.isFile && it.path.startsWith(privateRoot.path + File.separator) }) {
                    "Only staged app files may be exported"
                }
                val outputs = JSArray()
                for (source in sources) {
                    // createDocument chooses a distinct name when needed; never truncate an unrelated file.
                    val dest = DocumentsContract.createDocument(resolver, parent, mime(source.name), source.name)
                        ?: throw IllegalStateException("Cannot create ${source.name}")
                    try {
                        val output = resolver.openOutputStream(dest, "wt") ?: error("Cannot write ${source.name}")
                        output.use { out -> source.inputStream().use { input -> input.copyTo(out, 1024 * 1024) } }
                    } catch (e: Exception) { DocumentsContract.deleteDocument(resolver, dest); throw e }
                    outputs.put(dest.toString())
                }
                invoke.resolve(JSObject().put("files", outputs))
            } catch (e: Exception) { invoke.reject(e.message ?: "Cannot export files") }
        }.start()
    }
}
