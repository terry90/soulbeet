plugins {
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.android.library) apply false
    alias(libs.plugins.kotlin.android) apply false
    alias(libs.plugins.kotlin.compose) apply false
}

// JVM tests need the host JNI library instead of the Android shared objects.
val conscryptVersion = libs.versions.conscrypt.get()
subprojects {
    tasks.withType<Test>().configureEach {
        systemProperty("robolectric.dependency.repo.url", "https://maven-central.storage-download.googleapis.com/maven2")
        // Keep Robolectric from replacing the JVM provider used to fetch the next SDK.
        // SoulbeetHttp and its tests still select Conscrypt explicitly.
        systemProperty("robolectric.conscryptMode", "OFF")
    }

    configurations.matching { it.name.endsWith("UnitTestRuntimeClasspath") }.configureEach {
        resolutionStrategy.dependencySubstitution {
            substitute(module("org.conscrypt:conscrypt-android"))
                .using(module("org.conscrypt:conscrypt-openjdk-uber:$conscryptVersion"))
        }
    }
}
