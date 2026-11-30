package org.remotehub.android.service

import android.inputmethodservice.InputMethodService

/**
 * Non-Root Android IME committing nine-key Pinyin text and remote-mic ASR transcriptions
 * directly into any foreground app (`commitText`) — zero virtual audio card needed!
 */
class RemoteImeService : InputMethodService() {

    companion object {
        @Volatile
        var activeInstance: RemoteImeService? = null
            private set

        fun commitDirectText(text: String, sendEnter: Boolean = false): Boolean {
            val ime = activeInstance ?: return false
            val ic = ime.currentInputConnection ?: return false
            // Propagate the real InputConnection result instead of hardcoding `true` (R8-16).
            val committed = ic.commitText(text, 1)
            if (!committed) {
                return false
            }
            return if (sendEnter) {
                ic.commitText("\n", 1)
            } else {
                true
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
        activeInstance = this
    }

    override fun onDestroy() {
        if (activeInstance === this) activeInstance = null
        super.onDestroy()
    }
}
