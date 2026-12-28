"""Freeze what Python's support agent sends, prints, returns and keeps.

    python tools/freeze_support.py

Writes tests/fixtures/support_conversation/cases.json.

NO NETWORK: the `websockets` module is replaced by a stand-in before
gekko.support is used, so nothing is sent anywhere. The stand-in records
each connection and each message, and plays back the parts of an answer.

Each case is a conversation of an agent:

    context_size   the argument of agent(), or null for the default
    steps          for each question: `question`, the `chunks` the server
                   streams, the message `sent`, what was `printed`, the
                   `answer` returned, the `context` kept afterwards, and
                   the `connects` made (uri, and whether an ssl context
                   that does not verify was passed)

`sent` has <REFERENCE> in place of the text in `reference`.

The last cases record how Python answers a certificate that cannot be
verified: it connects again with the verification turned off. The
Rust crate does not do that (see src/support.rs); the record is kept to
document the difference.
"""
import io
import json
import os
import ssl
import sys
import types
from contextlib import redirect_stdout

sys.path.insert(0, os.environ.get('GEKKO_REPO') or os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))

HERE = os.path.dirname(os.path.abspath(__file__))
TARGET = os.path.join(HERE, '..', 'tests', 'fixtures', 'support_conversation')

LOG = {'connects': [], 'sent': []}
SCRIPT = {'chunks': [], 'fail': 0}


class ConnectionClosedOK(Exception):
    pass


class FakeSocket:
    def __init__(self, chunks):
        self._chunks = list(chunks)

    async def send(self, message):
        LOG['sent'].append(message)

    async def recv(self):
        if not self._chunks:
            raise ConnectionClosedOK
        return self._chunks.pop(0)


class FakeConnect:
    """Stands in for websockets.connect(uri, ...)."""

    def __init__(self, uri, **kwargs):
        context = kwargs.get('ssl')
        LOG['connects'].append({
            'uri': uri,
            'unverified': bool(context is not None and context.verify_mode == ssl.CERT_NONE
                               and not context.check_hostname),
        })

    async def __aenter__(self):
        if SCRIPT['fail'] > 0:
            SCRIPT['fail'] -= 1
            raise ssl.SSLCertVerificationError(1, 'certificate verify failed (played back)')
        return FakeSocket(SCRIPT['chunks'])

    async def __aexit__(self, *exc):
        return False


fake = types.ModuleType('websockets')
fake.connect = FakeConnect
sys.modules['websockets'] = fake
sys.modules['websockets.exceptions'] = types.ModuleType('websockets.exceptions')
sys.modules['websockets.exceptions'].ConnectionClosedOK = ConnectionClosedOK

from gekko.support import SUPPORT_REFERENCE, agent  # noqa: E402

CONVERSATION = [
    ('How do I set an upper bound?', ['Use ', 'the `ub` ', 'argument: ', '`m.Var(ub=5)`.']),
    ('And a lower bound?', ['`lb`', '.']),
    ('What does IMODE=6 do?\nPlease be brief.', ['It is ', 'MPC.\n', '', 'Simultaneous\n\ncontrol.']),
    ('Units: \u00b0C or K? \u2603', ['Either \u2014 ', 'be consistent. ', '\U0001F600']),
    ('', []),
    ('### New Question: a question with the markers', ['One part only']),
]


def converse(context_size, fail_first=()):
    a = agent() if context_size is None else agent(context_size=context_size)
    assert a.nb is False
    steps = []
    for index, (question, chunks) in enumerate(CONVERSATION):
        LOG['connects'].clear()
        LOG['sent'].clear()
        SCRIPT['chunks'] = chunks
        SCRIPT['fail'] = 1 if index in fail_first else 0
        out = io.StringIO()
        with redirect_stdout(out):
            answer = a.ask(question)
        steps.append({
            'question': question,
            'chunks': chunks,
            'sent': [text.replace(SUPPORT_REFERENCE, '<REFERENCE>') for text in LOG['sent']],
            'printed': out.getvalue(),
            'answer': answer,
            'context': [list(pair) for pair in a.history()],
            'connects': [dict(c) for c in LOG['connects']],
            'built': a._build_context('next'),
        })
    return {'context_size': context_size, 'steps': steps}


def failing():
    """Both connections fail: the error leaves the agent, the context is kept."""
    a = agent()
    LOG['connects'].clear()
    LOG['sent'].clear()
    SCRIPT['chunks'] = ['never sent']
    SCRIPT['fail'] = 2
    try:
        a.ask('a question')
        error = None
    except Exception as err:  # noqa: BLE001
        error = {'type': type(err).__name__, 'message': str(err)}
    return {
        'error': error,
        'context': [list(pair) for pair in a.history()],
        'connects': [dict(c) for c in LOG['connects']],
        'sent': list(LOG['sent']),
    }


def untrusted_tls_server(certificate, key):
    """Serve TLS on 127.0.0.1 with a certificate that no authority signed.

        openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=127.0.0.1 \\
            -addext subjectAltName=IP:127.0.0.1 -keyout key.pem -out cert.pem
        python tools/freeze_support.py --untrusted-tls-server cert.pem key.pem

    Prints the port. Run the test `a_certificate_that_is_not_trusted_is_refused`
    of tests/support.rs with GEKKO_TEST_UNTRUSTED_WSS_PORT set to it. The
    server prints what each connection came to: a client that verifies the
    certificate ends the handshake, and no request arrives.
    """
    import socket
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(certificate, key)
    listener = socket.create_server(('127.0.0.1', 0))
    print('port', listener.getsockname()[1], flush=True)
    while True:
        raw, _ = listener.accept()
        try:
            with context.wrap_socket(raw, server_side=True) as tls:
                tls.settimeout(5)
                request = tls.recv(4096)
                print('REQUEST RECEIVED', len(request), 'bytes', flush=True)
        except Exception as err:  # noqa: BLE001
            print('handshake ended:', type(err).__name__, err, flush=True)


if __name__ == '__main__':
    if sys.argv[1:2] == ['--untrusted-tls-server']:
        untrusted_tls_server(sys.argv[2], sys.argv[3])
        sys.exit(0)
    cases = {
        'reference': SUPPORT_REFERENCE,
        'conversations': [converse(size) for size in (None, 1, 2, 3, 4, 10, 0)],
        'python_retry_without_verification': converse(None, fail_first=(1,)),
        'python_both_connections_fail': failing(),
    }
    os.makedirs(TARGET, exist_ok=True)
    with open(os.path.join(TARGET, 'cases.json'), 'w', newline='\n') as f:
        json.dump(cases, f, indent=1)
    print(len(cases['conversations']), 'conversations')
