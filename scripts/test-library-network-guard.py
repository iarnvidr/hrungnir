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

    def test_incomplete(self):
        with self.assertRaisesRegex(ValueError, 'Incomplete network trace'):
            guard.check_trace('41 connect(4,  <unfinished ...>')


if __name__ == '__main__':
    unittest.main()
