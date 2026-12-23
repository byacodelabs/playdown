# Rust reaches these over JNI by name.
-keep class com.zico.playdown.mobile.Alerts { *; }
-keep class com.zico.playdown.mobile.ActionReceiver { *; }

# QR scanner (tauri-plugin-barcode-scanner → ML Kit + CameraX). ML Kit looks
# its parts up by class name and builds them with their empty constructor; a
# release build that strips those (NoSuchMethodException ...Registrar.<init>)
# leaves the scanner without a barcode reader and the app crashes on scan.
-keep class * implements com.google.firebase.components.ComponentRegistrar { <init>(); }
-keep class com.google.mlkit.** { *; }
-keep class com.google.android.gms.internal.mlkit_vision_barcode.** { *; }
-keep class com.google.android.gms.internal.mlkit_vision_barcode_bundled.** { *; }
-keep class com.google.android.gms.internal.mlkit_vision_common.** { *; }
-keep class com.google.android.gms.internal.mlkit_common.** { *; }
-keep class app.tauri.barcodescanner.** { *; }
-dontwarn com.google.mlkit.**
