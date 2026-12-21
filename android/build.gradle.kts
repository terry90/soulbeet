plugins {
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.android.library) apply false
    alias(libs.plugins.kotlin.android) apply false
    alias(libs.plugins.kotlin.compose) apply false
}

// JVM tests need the host JNI library instead of the Android shared objects.
val conscryptVersion = libs.versions.conscrypt.get()
subprojects {
    configurations.matching { it.name.endsWith("UnitTestRuntimeClasspath") }.configureEach {
        resolutionStrategy.dependencySubstitution {
            substitute(module("org.conscrypt:conscrypt-android"))
                .using(module("org.conscrypt:conscrypt-openjdk-uber:$conscryptVersion"))
        }
    }
}
