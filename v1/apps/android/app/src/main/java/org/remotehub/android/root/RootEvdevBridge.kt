package org.remotehub.android.root

/**
 * Optional Root / Shizuku enhanced mode bridge.
 *
 * When explicitly enabled on rooted Android devices, spawns the Linux-shared Rust `evdev`
 * (`EVIOCGRAB`) + `uinput` daemon (`v1/crates/hal-linux` built for `aarch64-linux-android`)
 * for kernel-level exclusive capture and hardware-grade key/mouse injection.
 */
object RootEvdevBridge {
    const val DAEMON_NAME = "remotehub-evdev-daemon"

    fun isRootAvailable(): Boolean =
        runCatching {
            val proc = ProcessBuilder("su", "-c", "id").start()
            proc.waitFor() == 0
        }.getOrDefault(false)
}
