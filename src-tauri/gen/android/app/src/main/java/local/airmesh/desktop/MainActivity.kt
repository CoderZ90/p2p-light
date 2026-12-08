package local.airmesh.desktop

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.view.View
import androidx.activity.enableEdgeToEdge
import androidx.activity.OnBackPressedCallback
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
    private var multicastLock: WifiManager.MulticastLock? = null

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (intent.action != BackgroundReceiveService.REVIEW) setIntent(intent)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (BackgroundReceiveService.enabled && moveTaskToBack(true)) return
                isEnabled = false
                try {
                    onBackPressedDispatcher.onBackPressed()
                } finally {
                    isEnabled = true
                }
            }
        })
        val content = findViewById<View>(android.R.id.content)
        ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
            val safeArea = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime()
            )
            view.setPadding(safeArea.left, safeArea.top, safeArea.right, safeArea.bottom)
            insets
        }
        ViewCompat.requestApplyInsets(content)

        if (Build.VERSION.SDK_INT >= 37 &&
            checkSelfPermission(Manifest.permission.ACCESS_LOCAL_NETWORK) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(Manifest.permission.ACCESS_LOCAL_NETWORK), 1)
        }
    }

    override fun onStart() {
        super.onStart()
        BackgroundReceiveService.setVisible(true)
    }

    override fun onResume() {
        super.onResume()
        try {
            multicastLock = applicationContext.getSystemService(WifiManager::class.java)
                ?.createMulticastLock("Airpeer")?.apply { acquire() }
        } catch (error: RuntimeException) {
            Log.w("Airpeer", "Could not enable Wi-Fi multicast reception", error)
        }
    }

    override fun onPause() {
        multicastLock?.release()
        multicastLock = null
        super.onPause()
    }

    override fun onStop() {
        BackgroundReceiveService.setVisible(false)
        super.onStop()
        if (!isChangingConfigurations) {
            getSharedPreferences("updates", MODE_PRIVATE).edit().putBoolean("checkOnReturn", true).apply()
        }
    }
}
