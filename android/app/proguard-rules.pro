# Preserve JNA runtime and native dispatch structures
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { *; }
-dontwarn java.awt.*
-dontwarn com.sun.jna.**

# Preserve UniFFI generated Kotlin/JNA bindings
-keep class uniffi.** { *; }
-keepclassmembers class uniffi.** { *; }

# Keep kotlinx.serialization DTOs and generated serializers
-keepattributes *Annotation*, InnerClasses
-dontnote kotlinx.serialization.AnnotationsKt
-keepclassmembers class kotlinx.serialization.json.** {
    *** Companion;
}
-keepclasseswithmembers class kotlinx.serialization.json.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keep,includedescriptorclasses class dev.cervine.kitchen.**$$serializer { *; }
-keepclassmembers class dev.cervine.kitchen.** {
    *** Companion;
}
-keepclasseswithmembers class dev.cervine.kitchen.** {
    kotlinx.serialization.KSerializer serializer(...);
}
