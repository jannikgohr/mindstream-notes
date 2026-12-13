package com.jannikgohr.mindstream_notes

import android.util.Log
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.util.concurrent.Executors

/**
 * Accepts app commands from the app's main frame only. The stock `ipc`
 * bridge is a JavascriptInterface, which Android exposes to every frame and
 * which cannot tell its callers apart; a message listener can.
 */
object MainFrameIpc {
  private const val NAME = "ipc"

  // The JavascriptInterface ran commands off the UI thread, in order.
  private val dispatcher = Executors.newSingleThreadExecutor()

  fun install(webView: RustWebView) {
    // onWebViewCreate runs in the main-thread task that then queues the first
    // load and adds the stock bridge. Posted ahead of that load, this runs
    // after the bridge is added and before any page sees it.
    webView.post {
      webView.removeJavascriptInterface(NAME)
      if (!WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
        Log.e("MainFrameIpc", "WebView has no message listener support; app commands are off")
        return@post
      }
      WebViewCompat.addWebMessageListener(webView, NAME, setOf("*")) { _, message, origin, isMainFrame, _ ->
        if (!isMainFrame || origin.host == null) return@addWebMessageListener
        val body = try { message.data } catch (e: IllegalStateException) { null }
          ?: return@addWebMessageListener
        val url = origin.buildUpon().path("/").build().toString()
        dispatcher.execute { Rust.ipc(webView.id, url, body) }
      }
    }
  }
}
