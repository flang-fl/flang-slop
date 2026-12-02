import org.jetbrains.intellij.platform.gradle.TestFrameworkType

plugins {
    id("org.jetbrains.kotlin.jvm") version "2.4.21"
    id("org.jetbrains.intellij.platform") version "2.20.1"
}

group = "dev.flang"
version = "0.1.0"

repositories {
    mavenCentral()
    intellijPlatform { defaultRepositories() }
}

/** A local IDE to compile against, so building does not download one. */
val localIde: String? = providers.gradleProperty("flang.localIde").orNull
    ?: listOf("rustrover", "intellij-idea")
        .map { "${System.getProperty("user.home")}/.local/share/JetBrains/Toolbox/apps/$it" }
        .firstOrNull { file(it).resolve("product-info.json").exists() }

dependencies {
    intellijPlatform {
        if (localIde != null) local(localIde) else intellijIdea("2026.2")
        testFramework(TestFrameworkType.Platform)
    }
    testImplementation("junit:junit:4.13.2")
    testRuntimeOnly("org.opentest4j:opentest4j:1.3.0")
}

// 2026.x IDEs run on Java 25; the IntelliJ Platform plugin sets Kotlin's target to match.
java {
    sourceCompatibility = JavaVersion.VERSION_25
    targetCompatibility = JavaVersion.VERSION_25
}

intellijPlatform {
    buildSearchableOptions = false
    pluginConfiguration {
        ideaVersion {
            sinceBuild = "252"
            untilBuild = provider { null }
        }
    }
}
