# Preserve UniFFI generated JNA interface & callback classes for R8/ProGuard.
-keep class org.soulbeet.core.** { *; }
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }

# JNA exposes desktop window helpers in Native.AWT. Android has no AWT and
# the UniFFI bindings never use those helpers.
-dontwarn java.awt.Component
-dontwarn java.awt.GraphicsEnvironment
-dontwarn java.awt.HeadlessException
-dontwarn java.awt.Window
