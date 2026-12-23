package com.zico.playdown.mobile

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/** Allow / Deny on a notification. Rust holds the connection; this just tells it. */
class ActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val computer = intent.getStringExtra("computer") ?: return
        val session = intent.getStringExtra("session") ?: return
        val req = intent.getStringExtra("req") ?: return
        val act = intent.getStringExtra("act") ?: return
        try {
            Alerts.nativeAction(computer, session, req, act)
        } catch (e: UnsatisfiedLinkError) {
            return // the app's native library is not loaded: nothing can answer
        }
        intent.getStringExtra("key")?.let { Alerts.cancel(context, it) }
    }
}
