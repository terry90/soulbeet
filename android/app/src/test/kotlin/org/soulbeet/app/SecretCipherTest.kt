package org.soulbeet.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import org.soulbeet.app.data.SecretCipher

class SecretCipherTest {

    @Test
    fun emptyInputsRoundTripWithoutTouchingKeystore() {
        assertEquals("", SecretCipher.encrypt(""))
        assertEquals("", SecretCipher.decrypt(""))
    }

    @Test
    fun encryptFailsClosedWhenAndroidKeystoreIsUnavailable() {
        assertThrows(SecurityException::class.java) {
            SecretCipher.encrypt("sensitive-session-token")
        }
    }

    @Test
    fun decryptPreservesLegacyUnencryptedValuesAndFailsSafeOnMissingKeystore() {
        assertEquals("legacy-token", SecretCipher.decrypt("legacy-token"))
        assertEquals("", SecretCipher.decrypt("enc:v1:AAAA"))
    }
}
