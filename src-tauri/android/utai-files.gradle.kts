extensions.getByType<com.android.build.gradle.BaseExtension>().sourceSets.apply {
    getByName("main").java.srcDir("../../../android/src/main/java")
    for (variant in listOf("debug", "release")) {
        val overlay = getByName(variant).manifest
        check(!overlay.srcFile.exists()) { "Merge the vocal render service into the existing $variant manifest" }
        overlay.srcFile("../../../android/render-service-manifest.xml")
    }
}
apply(from = "../../../android/utai-release.gradle.kts")
