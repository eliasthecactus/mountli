# Native code finds these classes and their fields by name.
-keep class com.sun.jna.** { *; }
-keep class uniffi.mountli_ffi.** { *; }
# JNA can also work with windows on a computer.
-dontwarn java.awt.**
