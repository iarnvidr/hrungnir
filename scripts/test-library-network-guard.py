"""Parser cases for the native smoke network guard; no network or app needed."""
import importlib.util
import pathlib
import unittest

spec = importlib.util.spec_from_file_location('guard', pathlib.Path(__file__).with_name('library-network-guard.py'))
guard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guard)


class TraceTests(unittest.TestCase):
    def test_interleaved_loopback(self):
        guard.check_trace('''41 connect(4, {sa_family=AF_INET, sin_addr=inet_addr("127.0.0.1")}, 16 <unfinished ...>
42 sendto(3, "sa_family=AF_INET", 17, 0, NULL, 0) = 17
41 <... connect resumed>) = 0''')

    def test_mixed_datagrams(self):
        with self.assertRaisesRegex(ValueError, 'Non-loopback destination: 2001:db8::1'):
            guard.check_trace('''41 sendmmsg(4, [{msg_name={sa_family=AF_INET, sin_addr=inet_addr("127.0.0.1")}}, {msg_name={sa_family=AF_INET6, sin6_addr=inet_pton(AF_INET6, "2001:db8::1")}}], 2, 0) = -1 ENETUNREACH''')

    def test_strace_ipv6_decoder(self):
        guard.check_trace('41 sendto(4, "x", 1, 0, {sa_family=AF_INET6, sin6_port=htons(9), inet_pton(AF_INET6, "::1", &sin6_addr), sin6_scope_id=0}, 28) = -1 ECONNREFUSED')

    def test_opaque_or_partial_destinations(self):
        for line in (
            '41 connect(4, 0x1234, 16) = -1 EFAULT',
            '41 sendmsg(4, {msg_name=0x1234}, 0) = -1 EFAULT',
            '41 sendmmsg(4, [{msg_name=NULL}], 2, 0) = 1',
        ):
            with self.subTest(line=line), self.assertRaises(ValueError):
                guard.check_trace(line)

    def test_requires_completed_call_and_loopback_evidence(self):
        for line in ('41 connect(4, {sa_family=AF_INET, sin_addr=inet_addr("127.0.0.1")}, 16',
                     '41 sendto(4, ") = 17 ", 7, 0, {sa_family=AF_INET, sin_addr=inet_addr("127.0.0.1")}, 16',
                     '41 --- SIGCHLD {si_signo=SIGCHLD} ---'):
            with self.subTest(line=line), self.assertRaises(ValueError):
                guard.check_trace(line)

    def test_incomplete(self):
        with self.assertRaisesRegex(ValueError, 'Incomplete network trace'):
            guard.check_trace('41 connect(4,  <unfinished ...>')


if __name__ == '__main__':
    unittest.main()
