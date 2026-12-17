# The Java API is accessed from the native/ORT training layer and is not
# necessarily visible to R8's static reachability analysis. Keep the matching
# Java API shipped with the pinned ORT 1.24.3 core/JNI build.
-keep class ai.onnxruntime.** { *; }
-keep @app.tauri.annotation.TauriPlugin class com.utaisynthesizer.app.TrainingPlugin { *; }
-keepclassmembers class com.utaisynthesizer.app.TrainingPlugin { *; }
