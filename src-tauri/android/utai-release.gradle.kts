// Release policy lives outside the generated Android checkout.
extensions.configure<com.android.build.gradle.BaseExtension> {
    // The generated project receives valid SemVer from Tauri; Android's public
    // versionName keeps the upstream version followed by our numeric revision.
    defaultConfig.versionName = defaultConfig.versionName?.replace("+android.", ".")
    val keyPath = System.getenv("UTAI_ANDROID_STORE_FILE")
    val signing = if (!keyPath.isNullOrBlank()) signingConfigs.maybeCreate("utaiRelease").apply {
        storeFile = file(keyPath)
        storePassword = System.getenv("UTAI_ANDROID_STORE_PASSWORD")
        keyAlias = System.getenv("UTAI_ANDROID_KEY_ALIAS")
        keyPassword = System.getenv("UTAI_ANDROID_KEY_PASSWORD")
        enableV1Signing = true // Android 7 is the minimum supported version.
        enableV2Signing = true
    } else null
    buildTypes.getByName("release").apply {
        isDebuggable = false
        isJniDebuggable = false
        isMinifyEnabled = true
        manifestPlaceholders["usesCleartextTraffic"] = "false"
        if (signing != null) signingConfig = signing
        // Same optimized release code, isolated install identity for device smoke tests.
        if (project.hasProperty("utaiReleaseCheck")) applicationIdSuffix = ".releasecheck"
    }
}
