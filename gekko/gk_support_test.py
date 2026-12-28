"""Tests of gekko.support with a stand-in for the chat server (no network).

    python -m unittest gekko.gk_support_test -v
"""
import asyncio
import contextlib
import io
import ssl
import sys
import types
import unittest
from unittest.mock import patch

from gekko import support


class ClosedOK(Exception):
    pass


class FakeSocket:
    """Gives the parts, then closes, stays silent or raises."""

    def __init__(self, parts, end, sent):
        self.parts, self.end, self.sent = list(parts), end, sent

    async def send(self, text):
        self.sent.append(text)

    async def recv(self):
        if self.parts:
            return self.parts.pop(0)
        if self.end == 'silent':
            await asyncio.sleep(60)
        raise self.end


class TestSupport(unittest.TestCase):
    def ask(self, parts, end='silent', question='q', agent=None, connect_errors=()):
        self.sent, self.connects, errors = [], [], list(connect_errors)
        test = self

        @contextlib.asynccontextmanager
        async def connect(uri, **options):
            test.connects.append((uri, options))
            if errors:
                raise errors.pop(0)
            yield FakeSocket(parts, end, test.sent)

        module = types.ModuleType('websockets')
        module.connect = connect
        module.exceptions = types.ModuleType('websockets.exceptions')
        module.exceptions.ConnectionClosedOK = ClosedOK
        self.agent = agent or support.agent()
        self.printed = io.StringIO()
        with patch.dict(sys.modules, {'websockets': module, 'websockets.exceptions': module.exceptions}), \
                patch.object(support.agent, 'idle_timeout', 0.05), \
                patch.object(support.agent, 'first_timeout', 0.2), \
                contextlib.redirect_stdout(self.printed):
            return self.agent.ask(question)

    def test_silence_ends_an_answer(self):
        self.assertEqual(self.ask(['\n\nUse ', 'CPOPT.']), '\n\nUse CPOPT.')
        self.assertEqual(self.printed.getvalue(), '\n\nUse CPOPT.')
        self.assertEqual(self.connects[0][0], 'wss://hedengren.net/apmchat')

    def test_close_or_mark_ends_an_answer(self):
        self.assertEqual(self.ask(['a', 'b'], end=ClosedOK()), 'ab')
        self.assertEqual(self.ask(['a', '[DONE]', 'b']), 'a')

    def test_reference_and_conversation_are_sent(self):
        self.ask(['first answer'], question='first')
        self.ask(['second answer'], question='second', agent=self.agent)
        self.assertEqual(len(self.sent), 1)
        self.assertTrue(self.sent[0].startswith(support.SUPPORT_REFERENCE))
        self.assertIn('Prior Question for Context: first ### Prior Answer for Context: first answer', self.sent[0])
        self.assertTrue(self.sent[0].endswith('### New Question: second'))
        self.assertEqual(len(self.agent.history()), 2)

    def test_no_answer_is_an_error(self):
        with self.assertRaisesRegex(TimeoutError, 'did not answer'):
            self.ask([])
        self.assertEqual(self.agent.history(), [])

    def test_a_broken_answer_is_not_asked_again(self):
        with self.assertRaises(OSError):
            self.ask(['part'], end=OSError('broken'))
        self.assertEqual((len(self.connects), len(self.sent)), (1, 1))

    def test_only_a_certificate_error_connects_without_verification(self):
        error = ssl.SSLCertVerificationError(1, 'certificate verify failed')
        self.assertEqual(self.ask(['ok'], connect_errors=[error]), 'ok')
        self.assertEqual(self.connects[1][1]['ssl'].verify_mode, ssl.CERT_NONE)
        with self.assertRaises(OSError):
            self.ask(['ok'], connect_errors=[OSError('no network')])
        self.assertEqual(len(self.connects), 1)


if __name__ == '__main__':
    unittest.main()
