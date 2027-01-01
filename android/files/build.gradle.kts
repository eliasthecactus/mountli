// The documents provider. `scripts/android.sh` makes the native library and its Kotlin side first.
plugins {
    id("com.android.library") version "9.5.3"
}

android {
    namespace = "ch.benavo.mountli.files"
    compileSdk = 36

    defaultConfig {
        minSdk = 26
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    sourceSets["main"].apply {
        kotlin.directories.add("generated/kotlin")
        jniLibs.directories.add("generated/libraries")
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
}
