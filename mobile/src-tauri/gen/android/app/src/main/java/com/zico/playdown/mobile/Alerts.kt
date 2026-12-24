package com.zico.playdown.mobile

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import org.json.JSONObject

/**
 * Everything Android-specific about alerts. Rust calls the @JvmStatic methods
 * over JNI (platform.rs); the two `native*` functions go the other way.
 */
object Alerts {
    const val CH_ALERT = "alerts"
    const val CH_SERVICE = "watching"

    @JvmStatic external fun nativeAction(computer: String, session: String, req: String, act: String)
    @JvmStatic external fun nativeOpen(computer: String, ws: String, session: String)

    @Volatile @JvmField var visible = false

    private fun channels(ctx: Context) {
        if (Build.VERSION.SDK_INT < 26) return
        val nm = ctx.getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(
            NotificationChannel(CH_ALERT, "Sessions that need you", NotificationManager.IMPORTANCE_HIGH)
                .apply { description = "A terminal or Claude chat is waiting for you, or finished." }
        )
        nm.createNotificationChannel(
            NotificationChannel(CH_SERVICE, "Staying connected", NotificationManager.IMPORTANCE_MIN)
                .apply { description = "Shown while Playdown keeps watching your computers." }
        )
    }

    /** Paint the system bars like the page, so a dark theme has no light strips. */
    @JvmStatic fun bars(ctx: Context, color: Int, light: Boolean) {
        val a = MainActivity.current ?: return
        a.runOnUiThread {
            a.window.decorView.setBackgroundColor(color)
            val c = androidx.core.view.WindowCompat.getInsetsController(a.window, a.window.decorView)
            c.isAppearanceLightStatusBars = light
            c.isAppearanceLightNavigationBars = light
        }
    }

    // ---- tokens at rest: AES-GCM with a key that stays inside the Keystore ----
    private const val KEY_ALIAS = "playdown-tokens"

    private fun vaultKey(): javax.crypto.SecretKey {
        val ks = java.security.KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey(KEY_ALIAS, null) as? javax.crypto.SecretKey)?.let { return it }
        val g = javax.crypto.KeyGenerator.getInstance(android.security.keystore.KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        g.init(
            android.security.keystore.KeyGenParameterSpec.Builder(
                KEY_ALIAS,
                android.security.keystore.KeyProperties.PURPOSE_ENCRYPT or android.security.keystore.KeyProperties.PURPOSE_DECRYPT
            )
                .setBlockModes(android.security.keystore.KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(android.security.keystore.KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build()
        )
        return g.generateKey()
    }

    /** base64(iv || ciphertext), or null if the Keystore is unavailable. */
    @JvmStatic fun seal(ctx: Context, plain: String): String? = try {
        val c = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding")
        c.init(javax.crypto.Cipher.ENCRYPT_MODE, vaultKey())
        val out = c.iv + c.doFinal(plain.toByteArray(Charsets.UTF_8))
        android.util.Base64.encodeToString(out, android.util.Base64.NO_WRAP)
    } catch (e: Exception) {
        null
    }

    @JvmStatic fun unseal(ctx: Context, boxed: String): String? = try {
        val raw = android.util.Base64.decode(boxed, android.util.Base64.NO_WRAP)
        val c = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding")
        c.init(javax.crypto.Cipher.DECRYPT_MODE, vaultKey(), javax.crypto.spec.GCMParameterSpec(128, raw, 0, 12))
        String(c.doFinal(raw, 12, raw.size - 12), Charsets.UTF_8)
    } catch (e: Exception) {
        null
    }

    @JvmStatic fun appVisible(ctx: Context): Boolean = visible

    @JvmStatic fun canNotify(ctx: Context): Boolean {
        if (Build.VERSION.SDK_INT >= 33 &&
            ContextCompat.checkSelfPermission(ctx, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) return false
        return NotificationManagerCompat.from(ctx).areNotificationsEnabled()
    }

    @JvmStatic fun requestNotify(ctx: Context): Boolean {
        val a = MainActivity.current ?: return false
        a.runOnUiThread {
            if (Build.VERSION.SDK_INT >= 33) {
                a.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 71)
            } else {
                // Older Androids have it on already unless the user turned it off.
                a.startActivity(
                    Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                        .putExtra(Settings.EXTRA_APP_PACKAGE, a.packageName)
                )
            }
        }
        return true
    }

    @JvmStatic fun batteryUnrestricted(ctx: Context): Boolean =
        ctx.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(ctx.packageName)

    /** The list of apps, not a one-tap exemption: that needs a permission Play restricts. */
    @JvmStatic fun batterySettings(ctx: Context): Boolean {
        val a = MainActivity.current ?: return false
        a.runOnUiThread { a.startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)) }
        return true
    }

    private fun idOf(key: String) = key.hashCode()

    @JvmStatic fun cancel(ctx: Context, key: String) {
        NotificationManagerCompat.from(ctx).cancel(key, idOf(key))
    }

    @JvmStatic fun post(ctx: Context, json: String) {
        if (!canNotify(ctx)) return
        channels(ctx)
        val j = JSONObject(json)
        val key = j.getString("key")
        val computer = j.getString("computer")
        val ws = j.getString("ws")
        val session = j.getString("session")
        val req = j.optString("req", "")

        val open = Intent(ctx, MainActivity::class.java)
            .setAction("dev.playdown.OPEN")
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            .putExtra("computer", computer).putExtra("ws", ws).putExtra("session", session)
        val tap = PendingIntent.getActivity(ctx, idOf(key), open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)

        val lockVisible = j.optBoolean("lock_visible", false)
        val publicVersion = NotificationCompat.Builder(ctx, CH_ALERT)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(j.getString("public_title"))
            .setContentText(j.getString("public_text"))
            .build()

        val b = NotificationCompat.Builder(ctx, CH_ALERT)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(j.getString("title"))
            .setContentText(j.getString("text"))
            .setStyle(NotificationCompat.BigTextStyle().bigText(j.getString("text")))
            .setContentIntent(tap)
            .setAutoCancel(true)
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setOnlyAlertOnce(true)
            .setVisibility(if (lockVisible) NotificationCompat.VISIBILITY_PUBLIC else NotificationCompat.VISIBILITY_PRIVATE)
            .setPublicVersion(publicVersion)

        if (req.isNotEmpty()) {
            for ((label, act) in listOf("Allow" to "allow", "Deny" to "deny")) {
                val i = Intent(ctx, ActionReceiver::class.java)
                    .setAction("dev.playdown.$act.$key")
                    .putExtra("computer", computer).putExtra("session", session)
                    .putExtra("req", req).putExtra("act", act).putExtra("key", key)
                val pi = PendingIntent.getBroadcast(ctx, idOf(key + act), i, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
                // A locked phone must be unlocked before a button can approve a command.
                b.addAction(NotificationCompat.Action.Builder(0, label, pi).setAuthenticationRequired(true).build())
            }
        }
        NotificationManagerCompat.from(ctx).notify(key, idOf(key), b.build())
    }

    @JvmStatic fun service(ctx: Context, on: Boolean, text: String) {
        if (on) {
            channels(ctx)
            val i = Intent(ctx, ConnectionService::class.java).putExtra("text", text)
            try {
                ContextCompat.startForegroundService(ctx, i)
            } catch (e: Exception) {
                // Android refuses to start one from the background; the page
                // asks again the next time the app is opened.
            }
        } else {
            ctx.stopService(Intent(ctx, ConnectionService::class.java))
        }
    }
}
