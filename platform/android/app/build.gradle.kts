plugins {
    id("com.android.application")
}

android {
    namespace = "com.nexegs.app"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.nexegs.app"
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = "0.0.1"

        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
        }
        debug {
            isDebuggable = true
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    packaging {
        jniLibs {
            useLegacyPackaging = false
        }
    }
}

dependencies {
    // Uses the Android SDK directly alongside the native Rust cdylib.
}
