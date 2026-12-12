# Keep UniFFI / JNA bindings and Kotlin Compose app classes intact when shrinking is enabled.
-keep class org.soulbeet.core.** { *; }
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }

# Keep WorkManager workers instantiated via reflection.
-keep class org.soulbeet.app.data.ShareNotificationCheckWorker { *; }

# Keep Glance widget classes and ActionCallback implementations instantiated via reflection.
-keep class * implements androidx.glance.appwidget.action.ActionCallback { *; }
-keep class org.soulbeet.app.widget.** { *; }
