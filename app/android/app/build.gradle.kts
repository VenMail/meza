import java.util.Properties
import java.io.FileInputStream

plugins {
    id("com.android.application")
    id("kotlin-android")
    id("dev.flutter.flutter-gradle-plugin")
}

// Load keystore config from ../key.properties. Missing file = fall back
// to debug signing so `flutter run` still works for contributors.
val keystoreProperties = Properties().apply {
    val f = rootProject.file("key.properties")
    if (f.exists()) {
        load(FileInputStream(f))
    }
}

android {
    namespace = "me.brainpad.mezaam"
    compileSdk = flutter.compileSdkVersion
    ndkVersion = flutter.ndkVersion

    compileOptions {
        // Core library desugaring — required by
        // flutter_local_notifications ≥ 17 so the Android
        // `java.time`/`java.util.Optional` shims work back to minSdk.
        isCoreLibraryDesugaringEnabled = true
        sourceCompatibility = JavaVersion.VERSION_11
        targetCompatibility = JavaVersion.VERSION_11
    }

    kotlinOptions {
        jvmTarget = JavaVersion.VERSION_11.toString()
    }

    defaultConfig {
        applicationId = "me.brainpad.mezaam"
        minSdk = flutter.minSdkVersion
        targetSdk = flutter.targetSdkVersion
        versionCode = flutter.versionCode
        versionName = flutter.versionName
    }

    signingConfigs {
        create("release") {
            keyAlias = keystoreProperties["keyAlias"] as String?
            keyPassword = keystoreProperties["keyPassword"] as String?
            val storeFileName = keystoreProperties["storeFile"] as String?
            if (storeFileName != null) {
                storeFile = rootProject.file(storeFileName)
            }
            storePassword = keystoreProperties["storePassword"] as String?
            // Sign with ALL schemes so older Android (pre-N, v1 only)
            // and modern Android (v2/v3) both install cleanly. Missing
            // v1 (JAR) is the most common cause of "Problem parsing the
            // package" on OEM devices that still honour v1 verification.
            enableV1Signing = true
            enableV2Signing = true
            enableV3Signing = true
        }
    }

    buildTypes {
        release {
            // Fall back to debug signing if key.properties is missing or
            // the keystore file doesn't exist — keeps `flutter run` alive
            // for fresh clones.
            val relSigning = signingConfigs.getByName("release")
            signingConfig = if (relSigning.storeFile?.exists() == true) {
                relSigning
            } else {
                signingConfigs.getByName("debug")
            }
        }
    }
}

flutter {
    source = "../.."
}

dependencies {
    // Pairs with isCoreLibraryDesugaringEnabled above. Upstream-
    // recommended by flutter_local_notifications docs.
    coreLibraryDesugaring("com.android.tools:desugar_jdk_libs:2.1.2")
}
