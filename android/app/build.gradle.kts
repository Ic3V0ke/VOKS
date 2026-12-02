plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "dev.voks.agent"
    compileSdk = 35

    defaultConfig {
        applicationId = "dev.voks.agent"
        minSdk = 31
        targetSdk = 34
        versionCode = 11
        versionName = "0.0.1"
        testInstrumentationRunner = "dev.voks.agent.PhoneNotificationSmokeTest"
    }

    buildFeatures { aidl = true; buildConfig = true }
    sourceSets.getByName("main").assets.srcDir(rootProject.file("../third_party/licenses"))
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin { jvmToolchain(17) }

dependencies {
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("dev.rikka.shizuku:api:13.1.5")
    implementation("dev.rikka.shizuku:provider:13.1.5")
    testImplementation("junit:junit:4.13.2")
}
