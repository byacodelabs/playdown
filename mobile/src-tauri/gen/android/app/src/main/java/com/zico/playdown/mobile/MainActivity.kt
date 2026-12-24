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
    // A tablet turns freely (landscape shows files, the chat and the sessions side by side);
    // a phone stays portrait, so there is no "rotate your device" screen. The line between
    // them is 480dp, not 600dp: an 8" tablet is only about 530dp wide at its narrowest and
    // must not be treated as a phone. (From Android 16 a tablet may ignore this for apps
    // targeting 36+.)
    requestedOrientation =
      if (resources.configuration.smallestScreenWidthDp >= 480) ActivityInfo.SCREEN_ORIENTATION_FULL_USER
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
