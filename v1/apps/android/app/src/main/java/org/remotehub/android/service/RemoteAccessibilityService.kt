package org.remotehub.android.service

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.graphics.Path
import android.os.Build
import android.view.InputDevice
import android.view.KeyEvent
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo

/**
 * Non-Root global key interceptor, original-key suppressor, and gesture/UI runner.
 *
 * Strictly gates interception on:
 * 1. Active remote connection (`interceptEnabled`),
 * 2. Verified external remote input-device identity (including API 26–28 internal keypad exclusion),
 * 3. Actual bound handler returning `true` on initial press (repeats and key-up are ONLY consumed
 *    for keys whose initial `ACTION_DOWN` was explicitly accepted by the handler, R8-14, R9-09).
 */
class RemoteAccessibilityService : AccessibilityService() {

    companion object {
        @Volatile
        var instance: RemoteAccessibilityService? = null
            private set

        @Volatile
        var interceptEnabled: Boolean = false
            set(value) {
                field = value
                if (!value) {
                    instance?.clearAcceptedKeys()
                }
            }

        @Volatile
        var activeRemoteName: String = ""

        @Volatile
        var suppressedKeyCodes: Set<Int> = emptySet()

        /** Returns `true` ONLY when the key has an actual bound action and should be consumed. */
        @Volatile
        var onInterceptedKey: ((keyCode: Int, down: Boolean) -> Boolean)? = null

        private val INTERNAL_KEYPAD_PATTERNS = listOf(
            "gpio", "pmic", "qpnp", "mtk-kpd", "sec_key", "sec_touchkey",
            "qwerty", "generic", "virtual", "built-in", "internal", "touchscreen", "power",
        )

        internal fun isVerifiedExternalRemote(
            apiLevel: Int,
            isExternal: Boolean,
            isVirtual: Boolean,
            deviceId: Int,
            deviceName: String?,
            connectedRemoteName: String,
        ): Boolean {
            if (deviceId <= 0 || isVirtual) return false
            if (apiLevel >= Build.VERSION_CODES.Q) {
                return isExternal
            }
            // On API 26–28 (where `InputDevice.isExternal` does not exist), require a non-internal
            // device name matching the connected remote (when known) and exclude built-in keypads (R9-09).
            val clean = deviceName?.trim().orEmpty()
            if (clean.isEmpty()) return false
            val lower = clean.lowercase()
            if (INTERNAL_KEYPAD_PATTERNS.any { lower.contains(it) }) {
                return false
            }
            val expected = connectedRemoteName.trim()
            if (expected.isNotEmpty() && !expected.contains(":")) {
                return lower == expected.lowercase() || lower.contains(expected.lowercase())
            }
            return lower.contains("remote") || lower.contains("ble") || lower.contains("bt") || lower.contains("hid")
        }

        internal fun shouldInterceptKeyEvent(
            enabled: Boolean,
            isExternalDevice: Boolean,
            keyCode: Int,
            boundKeys: Set<Int>,
        ): Boolean = enabled && isExternalDevice && keyCode in boundKeys
    }

    private val acceptedDownLock = Any()
    private val acceptedDownKeys = HashSet<Int>()

    internal fun clearAcceptedKeys() {
        synchronized(acceptedDownLock) {
            acceptedDownKeys.clear()
        }
    }

    override fun onServiceConnected() {
        super.onServiceConnected()
        instance = this
    }

    override fun onDestroy() {
        clearAcceptedKeys()
        if (instance === this) instance = null
        super.onDestroy()
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) = Unit

    override fun onInterrupt() {
        clearAcceptedKeys()
    }

    private fun isExternalRemoteDevice(event: KeyEvent): Boolean {
        if (event.deviceId <= 0) return false
        val device: InputDevice = event.device ?: return false
        val externalFlag = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            device.isExternal
        } else {
            false
        }
        return isVerifiedExternalRemote(
            apiLevel = Build.VERSION.SDK_INT,
            isExternal = externalFlag,
            isVirtual = device.isVirtual,
            deviceId = event.deviceId,
            deviceName = device.name,
            connectedRemoteName = activeRemoteName,
        )
    }

    internal fun processKeyEdge(
        enabled: Boolean,
        isExternalDevice: Boolean,
        keyCode: Int,
        action: Int,
        repeatCount: Int,
        boundKeys: Set<Int>,
        handler: ((Int, Boolean) -> Boolean)?,
    ): Boolean {
        if (action == KeyEvent.ACTION_UP) {
            val wasAccepted = synchronized(acceptedDownLock) { acceptedDownKeys.remove(keyCode) }
            if (!wasAccepted) return false
            handler?.invoke(keyCode, false)
            return true
        }
        if (action != KeyEvent.ACTION_DOWN) return false
        if (!shouldInterceptKeyEvent(enabled, isExternalDevice, keyCode, boundKeys)) {
            return false
        }
        val activeHandler = handler ?: return false
        if (repeatCount == 0) {
            val accepted = activeHandler.invoke(keyCode, true)
            synchronized(acceptedDownLock) {
                if (accepted) {
                    acceptedDownKeys.add(keyCode)
                } else {
                    acceptedDownKeys.remove(keyCode)
                }
            }
            return accepted
        }
        // Only suppress repeats for a key whose initial ACTION_DOWN was actually accepted (R9-09)!
        return synchronized(acceptedDownLock) { keyCode in acceptedDownKeys }
    }

    override fun onKeyEvent(event: KeyEvent): Boolean = processKeyEdge(
        enabled = interceptEnabled,
        isExternalDevice = isExternalRemoteDevice(event),
        keyCode = event.keyCode,
        action = event.action,
        repeatCount = event.repeatCount,
        boundKeys = suppressedKeyCodes,
        handler = onInterceptedKey,
    )

    fun performScroll(up: Boolean) {
        val dm = resources.displayMetrics
        val x = dm.widthPixels * 0.5f
        val startY = dm.heightPixels * if (up) 0.35f else 0.72f
        val endY = dm.heightPixels * if (up) 0.72f else 0.35f
        val path = Path().apply {
            moveTo(x, startY)
            lineTo(x, endY)
        }
        val stroke = GestureDescription.StrokeDescription(path, 0, 220)
        dispatchGesture(GestureDescription.Builder().addStroke(stroke).build(), null, null)
    }

    fun clickNodeByLabel(label: String): Boolean {
        val root = rootInActiveWindow ?: return false
        val nodes = root.findAccessibilityNodeInfosByText(label)
        val target = nodes.firstOrNull { it.isClickable } ?: nodes.firstOrNull() ?: return false
        return target.performAction(AccessibilityNodeInfo.ACTION_CLICK)
    }
}
