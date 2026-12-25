plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "app.papermagi"
    compileSdk = 37
    // tools/build_android.py が、入っているNDKの版を渡す
    (project.findProperty("ndk") as String?)?.let { ndkVersion = it }

    defaultConfig {
        applicationId = "app.papermagi"
        // 論文のフォルダを直接読み書きする権限が、Android 11からの仕組みのため
        minSdk = 30
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
        // Rustの部分とpdfiumは、これだけを用意している
        ndk { abiFilters += "arm64-v8a" }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard.pro")
            // ストアには出さないので、開発用の鍵で署名する
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    sourceSets.getByName("main") {
        kotlin.directories += "generated/kotlin"
        assets.directories += "generated/assets"
        res.directories += "generated/res"
        jniLibs.directories += "generated/jniLibs"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.08.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    // Rustの呼び出しに使う（UniFFI）
    implementation("net.java.dev.jna:jna:5.18.1@aar")
}
