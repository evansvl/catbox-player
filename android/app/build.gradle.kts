plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

val repository = rootDir.parentFile
// One version for all players.
val playerVersion = Regex("(?m)^version = \"([0-9]+)\\.([0-9]+)\\.([0-9]+)\"")
    .find(repository.resolve("Cargo.toml").readText())!!.groupValues.drop(1).map(String::toInt)
// `-Pabis=x86_64` builds for the emulator only.
val targets = (findProperty("abis") as String? ?: "arm64-v8a,x86_64").split(",")

android {
    namespace = "moe.catbox.player"
    compileSdk { version = release(37) { minorApiLevel = 1 } }
    ndkVersion = "29.0.14206865"
    defaultConfig {
        // The app has nothing to do with catbox.moe itself.
        applicationId = "io.github.evansvl.catboxplayer"
        minSdk = 26
        targetSdk = 36
        versionName = playerVersion.joinToString(".")
        versionCode = playerVersion.fold(0) { code, part -> code * 1000 + part }
        ndk { abiFilters += targets }
    }
    // NewPipe's extractor uses more of Java than old versions of Android have.
    compileOptions { isCoreLibraryDesugaringEnabled = true }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    // Updates only install over an app that was signed with the same key.
    val keys = System.getenv("ANDROID_KEYSTORE")?.let { path ->
        signingConfigs.create("release") {
            storeFile = file(path)
            storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
            keyPassword = storePassword
            keyAlias = "catbox-player"
        }
    }
    buildTypes {
        debug {
            applicationIdSuffix = ".debug"
            buildConfigField("boolean", "FOR_TESTS", "true")
        }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard.pro")
            signingConfig = keys
            buildConfigField("boolean", "FOR_TESTS", "false")
        }
        // The release as it is, but for the server of the tests.
        create("trial") {
            initWith(getByName("release"))
            applicationIdSuffix = ".debug"
            signingConfig = signingConfigs.getByName("debug")
            buildConfigField("boolean", "FOR_TESTS", "true")
        }
    }
}

// The core in Rust and the Kotlin that calls it.
abstract class BuildCore : DefaultTask() {
    @get:Inject abstract val exec: ExecOperations
    @get:Internal abstract val repository: DirectoryProperty
    @get:Input abstract val abis: ListProperty<String>
    @get:Input abstract val optimized: Property<Boolean>
    @get:Input abstract val ndk: Property<String>
    @get:OutputDirectory abstract val libraries: DirectoryProperty
    @get:OutputDirectory abstract val bindings: DirectoryProperty

    // Cargo knows best whether there is anything to do.
    init { outputs.upToDateWhen { false } }

    @TaskAction
    fun run() {
        val root = repository.get().asFile
        val out = libraries.get().asFile
        out.deleteRecursively()
        exec.exec {
            workingDir = root
            environment("ANDROID_NDK_HOME", ndk.get())
            commandLine(buildList {
                addAll(listOf("cargo", "ndk", "--platform", "26", "-o", out.path))
                abis.get().forEach { addAll(listOf("-t", it)) }
                addAll(listOf("build", "--locked", "-p", "catbox-mobile", "--lib"))
                if (optimized.get()) add("--release")
            })
        }
        // Stripped libraries no longer tell what is in them, so one for this
        // computer is asked instead.
        val target = System.getenv("CARGO_TARGET_DIR")?.let(::File) ?: root.resolve("target")
        exec.exec {
            workingDir = root
            commandLine("cargo", "build", "--locked", "-p", "catbox-mobile", "--lib")
        }
        val library = listOf("libcatbox_mobile.so", "libcatbox_mobile.dylib", "catbox_mobile.dll")
            .map { target.resolve("debug/$it") }.first { it.exists() }
        exec.exec {
            workingDir = root
            commandLine(
                "cargo", "run", "--locked", "-p", "catbox-mobile", "--features", "bindgen",
                "--bin", "uniffi-bindgen", "--", "generate", "--library", library.path,
                "--language", "kotlin", "--no-format", "--out-dir", bindings.get().asFile.path,
            )
        }
    }
}

androidComponents {
    onVariants { variant ->
        val name = variant.name.replaceFirstChar(Char::uppercase)
        val core = tasks.register<BuildCore>("build${name}Core") {
            repository = rootDir.parentFile
            abis = targets
            optimized = variant.buildType != "debug"
            ndk = sdkComponents.ndkDirectory.map { it.asFile.path }
        }
        variant.sources.jniLibs?.addGeneratedSourceDirectory(core, BuildCore::libraries)
        variant.sources.kotlin?.addGeneratedSourceDirectory(core, BuildCore::bindings)
    }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.1")
    implementation("androidx.media3:media3-exoplayer:1.11.2")
    implementation("androidx.media3:media3-session:1.11.2")
    // UniFFI calls the core through it.
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    // Reads the pairing code from the screen of the computer.
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
    // Finds the sound behind links to other sites.
    implementation("com.github.TeamNewPipe:NewPipeExtractor:v0.27.3")
    coreLibraryDesugaring("com.android.tools:desugar_jdk_libs_nio:2.1.5")
}
