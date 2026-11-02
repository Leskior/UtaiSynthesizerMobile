extensions.getByType<com.android.build.gradle.BaseExtension>().sourceSets.getByName("main").java.srcDir("../../../android/src/main/java")
apply(from = "../../../android/utai-release.gradle.kts")
