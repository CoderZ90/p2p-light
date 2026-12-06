package local.airmesh.desktop

import java.util.UUID

internal class ShareReceipt<T : Any> {
    private var pending: Pair<T, String>? = null

    fun forShare(share: T): String {
        pending?.let { (current, token) -> if (share === current) return token }
        return UUID.randomUUID().toString().also { pending = share to it }
    }

    fun acknowledge(share: T, token: String): Boolean {
        val (current, expected) = pending ?: return false
        if (current !== share || expected != token) return false
        pending = null
        return true
    }
}
