package local.airmesh.desktop

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ShareReceiptTest {
    @Test
    fun failedImportCanRetryUntilAcknowledged() {
        val inbox = ShareReceipt<Any>()
        val share = Any()
        val token = inbox.forShare(share)
        assertEquals(token, inbox.forShare(share))
        assertTrue(inbox.acknowledge(share, token))
        assertFalse(inbox.acknowledge(share, token))
    }

    @Test
    fun acknowledgmentCannotConsumeANewerShare() {
        val inbox = ShareReceipt<Any>()
        val original = Any()
        val next = Any()
        val oldToken = inbox.forShare(original)
        assertFalse(inbox.acknowledge(next, oldToken))
        val newToken = inbox.forShare(next)
        assertNotEquals(oldToken, newToken)
        assertFalse(inbox.acknowledge(next, oldToken))
        assertTrue(inbox.acknowledge(next, newToken))
    }
}
