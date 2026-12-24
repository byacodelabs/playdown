package com.zico.playdown.mobile

import android.content.Intent
import android.content.pm.ActivityInfo
import android.os.Bundle
import android.view.View
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  companion object {
    @Volatile @JvmField var current: MainActivity? = null
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    // A tablet is used landscape, a phone portrait; no "rotate your device" screen.
    // (From Android 16 a tablet may ignore this for apps targeting 36+.)
    requestedOrientation =
      if (resources.configuration.smallestScreenWidthDp >= 600) ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
      else ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
    super.onCreate(savedInstanceState)
    // Edge to edge: keep the page clear of the status/navigation bars and, with
    // the keyboard up, of the keyboard (the page shrinks instead of being covered).
    ViewCompat.setOnApplyWindowInsetsListener(findViewById<View>(android.R.id.content)) { v, w ->
      val i = w.getInsets(
        WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime()
      )
      v.setPadding(i.left, i.top, i.right, i.bottom)
      WindowInsetsCompat.CONSUMED
    }
    current = this
    handle(intent)
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    handle(intent)
  }

  override fun onResume() {
    super.onResume()
    Alerts.visible = true
  }

  override fun onPause() {
    Alerts.visible = false
    super.onPause()
  }

  override fun onDestroy() {
    if (current === this) current = null
    super.onDestroy()
  }

  /** A tapped notification carries which computer / project / session to open. */
  private fun handle(i: Intent?) {
    val c = i?.getStringExtra("computer") ?: return
    i.removeExtra("computer")
    try {
      Alerts.nativeOpen(c, i.getStringExtra("ws") ?: "main", i.getStringExtra("session") ?: "")
    } catch (e: UnsatisfiedLinkError) {
      // Rust not up yet on a cold start: nothing to tell.
    }
  }
}
