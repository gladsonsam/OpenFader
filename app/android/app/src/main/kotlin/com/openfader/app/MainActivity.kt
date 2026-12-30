package com.openfader.app

import android.content.Context
import android.content.Intent
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import androidx.core.content.FileProvider
import java.io.File
import java.net.Inet4Address
import java.net.InetAddress
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

/// Lets the installer of Android read a downloaded update.
class UpdateFiles : FileProvider()

class MainActivity : FlutterActivity() {
    private var netCallback: ConnectivityManager.NetworkCallback? = null
    private var multicastLock: WifiManager.MulticastLock? = null
    private var localWatch: ConnectivityManager.NetworkCallback? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        // Android hands over the join link of the first start again when it
        // restores the app or opens it from the recent apps.
        val again = savedInstanceState != null ||
            intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0
        if (again && intent.action == Intent.ACTION_VIEW) {
            intent = Intent(this, MainActivity::class.java)
        }
        super.onCreate(savedInstanceState)
        // The first frame of the app follows the start screen without a fade.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            splashScreen.setOnExitAnimationListener { it.remove() }
        }
    }

    override fun getFlutterEngineFlags(): List<String> {
        val flags = super.getFlutterEngineFlags()
        // The API 35 x86_64 emulator can exit on its first accelerated
        // frame. Release builds ignore renderer options from the Intent.
        if (Build.VERSION.SDK_INT != 35 || Build.HARDWARE != "ranchu" ||
            Build.SUPPORTED_ABIS.firstOrNull() != "x86_64" ||
            flags.any { it.startsWith("--enable-impeller") || it == "--enable-software-rendering" }
        ) return flags
        return flags + listOf("--enable-software-rendering", "--enable-impeller=false")
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        val wifiNet = MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            "openfader/wifi_net"
        )
        watchLocalNetwork(wifiNet)
        wifiNet.setMethodCallHandler { call, result ->
            when (call.method) {
                "sdkInt" -> result.success(Build.VERSION.SDK_INT)
                "bindWifi" -> result.success(bindWifi())
                "unbindWifi" -> result.success(unbindWifi())
                "prepareConnection" -> result.success(prepareConnection(call.argument<String>("host")))
                "scanStart" -> result.success(scanStart())
                "scanStop" -> result.success(scanStop())
                else -> result.notImplemented()
            }
        }
        MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            "openfader/app"
        ).setMethodCallHandler { call, result ->
            when (call.method) {
                "toBackground" -> result.success(moveTaskToBack(true))
                "install" -> {
                    // Android itself asks whether this app may install others.
                    val file = File(call.arguments as String)
                    startActivity(
                        Intent(Intent.ACTION_VIEW)
                            .setDataAndType(
                                FileProvider.getUriForFile(this, "$packageName.updates", file),
                                "application/vnd.android.package-archive"
                            )
                            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    )
                    result.success(null)
                }
                else -> result.notImplemented()
            }
        }
    }

    private fun connectivity(): ConnectivityManager? =
        getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager

    // Sockets stay with the network they were opened in. Another Wi-Fi, the same
    // one after a gap or a new address leaves them dead, so the app is told to
    // look at its connection. All of this runs on the main thread.
    private fun watchLocalNetwork(channel: MethodChannel) {
        endLocalWatch()
        val cm = connectivity() ?: return
        val main = Handler(Looper.getMainLooper())
        val watch = object : ConnectivityManager.NetworkCallback() {
            private var last: Pair<Network, Set<String>>? = null

            override fun onLinkPropertiesChanged(network: Network, link: LinkProperties) {
                // Temporary IPv6 addresses change all the time.
                val addresses = link.linkAddresses.map { it.address }
                    .filterIsInstance<Inet4Address>()
                    .mapNotNull { it.hostAddress }.toSet()
                if (addresses.isEmpty()) return
                main.post {
                    if (localWatch !== this) return@post
                    val before = last
                    last = network to addresses
                    if (before != null && before != last) {
                        channel.invokeMethod("networkChanged", null)
                    }
                }
            }

            override fun onLost(network: Network) {
                main.post {
                    if (localWatch !== this) return@post
                    // New sockets would go to the network that is gone.
                    if (cm.boundNetworkForProcess == network) cm.bindProcessToNetwork(null)
                }
            }
        }
        localWatch = watch
        try {
            cm.registerNetworkCallback(
                NetworkRequest.Builder()
                    .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                    .addTransportType(NetworkCapabilities.TRANSPORT_ETHERNET)
                    .build(),
                watch
            )
        } catch (_: Exception) {
            localWatch = null
        }
    }

    private fun endLocalWatch() {
        val watch = localWatch ?: return
        localWatch = null
        try {
            connectivity()?.unregisterNetworkCallback(watch)
        } catch (_: Exception) {
        }
    }

    // Resolve routing before opening any Rust sockets. Keep VPN routing for
    // remote desks; pin an on-link Wi-Fi desk even when Android prefers mobile
    // data because that venue Wi-Fi has no Internet. This applies to every driver.
    private fun prepareConnection(host: String?): Boolean {
        unbindWifi()
        return try {
            val cm = connectivity() ?: return false
            val target = InetAddress.getByName(host ?: return false)
            if (cm.getNetworkCapabilities(cm.activeNetwork)
                    ?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true) return true
            val wifi = cm.allNetworks.firstOrNull { network ->
                cm.getNetworkCapabilities(network)
                    ?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) == true &&
                    cm.getLinkProperties(network)?.routes?.any {
                        !it.isDefaultRoute && it.matches(target)
                    } == true
            }
            wifi == null || cm.bindProcessToNetwork(wifi)
        } catch (_: Exception) {
            false
        }
    }

    // Pin process traffic to a Wi-Fi network before probe/connect so the
    // desk unicast does not route out the mobile interface.
    private fun bindWifi(): Boolean {
        return try {
            val cm = connectivity() ?: return false
            if (netCallback != null) return true
            val req = NetworkRequest.Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                .build()
            val cb = object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) {
                    try {
                        cm.bindProcessToNetwork(network)
                    } catch (_: Exception) {
                    }
                }
            }
            netCallback = cb
            cm.requestNetwork(req, cb)
            true
        } catch (_: Exception) {
            false
        }
    }

    private fun unbindWifi(): Boolean {
        return try {
            val cm = connectivity()
            netCallback?.let { cb ->
                try {
                    cm?.unregisterNetworkCallback(cb)
                } catch (_: Exception) {
                }
            }
            netCallback = null
            try {
                cm?.bindProcessToNetwork(null)
            } catch (_: Exception) {
            }
            true
        } catch (_: Exception) {
            false
        }
    }

    private fun scanStart(): Boolean {
        return try {
            // Venue Wi-Fi often has no Internet, so Android may prefer mobile
            // data. Discovery opens new Rust sockets after this call returns;
            // pin them synchronously to the existing Wi-Fi network. A VPN or
            // an Ethernet-only device retains its normal routing. No MAC/SSID
            // access or network configuration changes are needed.
            val cm = connectivity() ?: return false
            if (cm.getNetworkCapabilities(cm.activeNetwork)
                    ?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) != true) {
                val wifi = cm.allNetworks.firstOrNull { network ->
                    cm.getNetworkCapabilities(network)
                        ?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) == true
                }
                if (wifi != null && !cm.bindProcessToNetwork(wifi)) return false
            }
            val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
                ?: return false
            val lock = multicastLock ?: wm.createMulticastLock("openfader_scan").also {
                it.setReferenceCounted(true)
                multicastLock = it
            }
            if (!lock.isHeld) lock.acquire()
            true
        } catch (_: Exception) {
            false
        }
    }

    private fun scanStop(): Boolean {
        return try {
            val lock = multicastLock
            if (lock != null && lock.isHeld) lock.release()
            true
        } catch (_: Exception) {
            false
        }
    }

    override fun onDestroy() {
        endLocalWatch()
        scanStop()
        unbindWifi()
        super.onDestroy()
    }

    override fun onStop() {
        // Never hold the multicast lock while backgrounded. In split screen a
        // paused app still shows and can be searching.
        try {
            val lock = multicastLock
            if (lock != null && lock.isHeld) lock.release()
        } catch (_: Exception) {
        }
        super.onStop()
    }
}
