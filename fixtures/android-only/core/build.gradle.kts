plugins {
    alias(libs.plugins.androidLibrary)
    alias(libs.plugins.kotlinAndroid)
}

android {
    namespace = "com.example.core"
    compileSdk = 35
    defaultConfig {
        minSdk = 24
    }
}

dependencies {
    testImplementation(libs.junit)
}
