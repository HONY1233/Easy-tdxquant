package com.hony.easytdx

/** JNI entry points implemented by crates/etdx-android. */
object NativeBridge {
    init {
        System.loadLibrary("etdx_android")
    }

    @JvmStatic
    external fun nativeVersion(): String

    @JvmStatic
    external fun nativeOpen(configJson: String): String

    @JvmStatic
    external fun nativeCall(handle: Long, method: String, paramsJson: String): String

    @JvmStatic
    external fun nativeClose(handle: Long): String
}
