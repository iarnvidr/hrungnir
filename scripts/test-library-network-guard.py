"""Parser cases for the native smoke network guard; no network or app needed."""
import importlib.util
import io
import pathlib
import tempfile
import unittest
from unittest import mock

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

    def test_controls_require_exact_reconstructed_syscall_evidence(self):
        local = '41 sendto(4, "x", 1, 0, {sa_family=AF_INET, sin_addr=inet_addr("127.0.0.1")}, 16) = 1'
        external = '42 sendto(4, "x", 1, 0, {sa_family=AF_INET, sin_addr=inet_addr("192.0.2.1")}, 16) = -1 ENETUNREACH'
        resumed = ('42 sendmmsg(4, [{msg_name={sa_family=AF_INET, sin_addr=inet_addr("192.0.2.1")}}], 1, 0 <unfinished ...>\n'
                   '42 <... sendmmsg resumed>) = -1 ENETUNREACH')
        guard.check_control(local, 'sendto', '127.0.0.1', external=False)
        guard.check_control(local + '\n' + resumed, 'sendmmsg', '192.0.2.1', external=True)
        with self.assertRaisesRegex(ValueError, 'missing exact'):
            guard.check_control(local, 'sendmmsg', '127.0.0.1', external=False)
        with self.assertRaisesRegex(ValueError, 'missing exact'):
            guard.check_control(local + '\n' + external, 'sendmmsg', '192.0.2.1', external=True)
        with self.assertRaisesRegex(ValueError, 'inconclusive.*Incomplete network message destinations'):
            guard.check_control('42 sendmmsg(4, 0x7ffc01234, 1, 0) = -1 ENETUNREACH',
                                'sendmmsg', '192.0.2.1', external=True)

    def test_verbose_sendmmsg_error_format(self):
        # v6.1's verbose decoder prints the input msg_hdr, without an output
        # msg_len on failure (see upstream tests/mmsg_name.c).
        record = ('42 sendmmsg(4, [{msg_hdr={msg_name={sa_family=AF_INET6, sin6_port=htons(9), '
                  'inet_pton(AF_INET6, "2001:db8::1", &sin6_addr), sin6_scope_id=0}, msg_namelen=28, '
                  'msg_iov=[{iov_base="probe", iov_len=5}], msg_iovlen=1, msg_controllen=0, msg_flags=0}}], '
                  '1, 0) = -1 ENETUNREACH (Network is unreachable)')
        guard.check_control(record, 'sendmmsg', '2001:db8::1', external=True)
        with self.assertRaisesRegex(ValueError, 'missing exact'):
            guard.check_control(record.replace('= -1 ENETUNREACH', '= 1'), 'sendmmsg',
                                '2001:db8::1', external=True)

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
                     '41 sendmsg(4, {msg_name={sa_family=AF_INET, sin_addr=inet_addr("127.0.0.1")}, msg_iov=[{iov_base=") = 17 ',
                     '41 --- SIGCHLD {si_signo=SIGCHLD} ---'):
            with self.subTest(line=line), self.assertRaises(ValueError):
                guard.check_trace(line)

    def test_cancelled_successful_worker_cannot_publish(self):
        handlers = {}
        worker = mock.Mock()
        worker.poll.return_value = 0
        with tempfile.TemporaryDirectory() as work:
            directory = pathlib.Path(work)

            def wait(**_kwargs):
                (directory / '.result.tmp').write_text('{}')
                handlers[guard.signal.SIGTERM](guard.signal.SIGTERM, None)
                return 0

            worker.wait.side_effect = wait
            with mock.patch.object(guard.sys, 'argv', [guard.__file__]), \
                    mock.patch.object(guard.signal, 'signal', side_effect=handlers.__setitem__), \
                    mock.patch.object(guard.tempfile, 'mkdtemp', return_value=work), \
                    mock.patch.object(guard.subprocess, 'Popen', return_value=worker):
                self.assertEqual(guard.main(), 130)
            self.assertFalse((directory / 'result.json').exists())
            self.assertFalse((directory / '.result.tmp').exists())
            self.assertFalse((directory / 'profiles').exists())

    def test_live_worker_cancellation_relay_then_fallback(self):
        for graceful in (True, False):
            with self.subTest(graceful=graceful), tempfile.TemporaryDirectory() as work:
                directory = pathlib.Path(work)
                handlers = {}
                worker = mock.Mock()
                worker.poll.return_value = None

                def wait(*, timeout=None):
                    if timeout is None:
                        worker.kill.assert_called_once()
                        return -9
                    if timeout == .2:
                        profile = directory / 'profiles' / 'xdg-test'
                        profile.mkdir()
                        (profile / 'db').write_text('isolated test data')
                        handlers[guard.signal.SIGINT](guard.signal.SIGINT, None)
                    elif timeout == 10:
                        self.assertTrue((directory / '.cancelled').exists())
                        worker.terminate.assert_not_called()
                        if graceful:
                            worker.poll.return_value = 130
                            return 130
                    elif timeout == 5:
                        self.assertTrue((directory / 'profiles' / 'xdg-test' / 'db').is_file())
                        worker.terminate.assert_called_once()
                    raise guard.subprocess.TimeoutExpired('worker', timeout)

                worker.wait.side_effect = wait
                with mock.patch.object(guard.sys, 'argv', [guard.__file__]), \
                        mock.patch.object(guard.signal, 'signal', side_effect=handlers.__setitem__), \
                        mock.patch.object(guard.tempfile, 'mkdtemp', return_value=work), \
                        mock.patch.object(guard.subprocess, 'Popen', return_value=worker) as spawn:
                    self.assertEqual(guard.main(), 130)
                    self.assertIs(spawn.call_args.kwargs['start_new_session'], True)
                self.assertEqual((directory / 'profiles').exists(), not graceful)
                self.assertEqual(worker.terminate.call_count, int(not graceful))
                self.assertEqual(worker.kill.call_count, int(not graceful))
                self.assertFalse((directory / 'result.json').exists())

    def test_worker_exit_seen_by_poll_cleans_scratch(self):
        for polls in ([130], [None, 130]):
            with self.subTest(polls=polls), tempfile.TemporaryDirectory() as work:
                directory = pathlib.Path(work)
                handlers = {}
                worker = mock.Mock()
                worker.poll.side_effect = polls

                def wait(*, timeout):
                    if timeout == .2:
                        (directory / 'profiles' / 'xdg-test').mkdir()
                        handlers[guard.signal.SIGINT](guard.signal.SIGINT, None)
                    raise guard.subprocess.TimeoutExpired('worker', timeout)

                worker.wait.side_effect = wait
                with mock.patch.object(guard.sys, 'argv', [guard.__file__]), \
                        mock.patch.object(guard.signal, 'signal', side_effect=handlers.__setitem__), \
                        mock.patch.object(guard.tempfile, 'mkdtemp', return_value=work), \
                        mock.patch.object(guard.subprocess, 'Popen', return_value=worker):
                    self.assertEqual(guard.main(), 130)
                worker.terminate.assert_not_called()
                self.assertFalse((directory / 'profiles').exists())
                self.assertFalse((directory / 'result.json').exists())

    def test_cancellation_after_commit_point_keeps_result(self):
        handlers = {}
        worker = mock.Mock()
        worker.wait.return_value = worker.poll.return_value = 0
        original_replace = pathlib.Path.replace
        with tempfile.TemporaryDirectory() as work:
            directory = pathlib.Path(work)
            (directory / '.result.tmp').write_text('{}')

            def replace(staged, destination):
                disposition = handlers[guard.signal.SIGTERM]
                if disposition != guard.signal.SIG_IGN:
                    disposition(guard.signal.SIGTERM, None)
                return original_replace(staged, destination)

            with mock.patch.object(guard.sys, 'argv', [guard.__file__]), \
                    mock.patch.object(guard.signal, 'signal', side_effect=handlers.__setitem__), \
                    mock.patch.object(guard.tempfile, 'mkdtemp', return_value=work), \
                    mock.patch.object(guard.subprocess, 'Popen', return_value=worker), \
                    mock.patch.object(pathlib.Path, 'replace', replace), \
                    mock.patch.object(guard.sys.stdout, 'write', side_effect=BrokenPipeError), \
                    mock.patch.object(pathlib.Path, 'unlink', side_effect=PermissionError):
                self.assertEqual(guard.main(), 0)
            self.assertEqual((directory / 'result.json').read_text(), '{}')

    def test_cleanup_failure_prevents_publication(self):
        worker = mock.Mock()
        worker.wait.return_value = 0
        with tempfile.TemporaryDirectory() as work:
            directory = pathlib.Path(work)
            (directory / '.result.tmp').write_text('{}')
            with mock.patch.object(guard.sys, 'argv', [guard.__file__]), \
                    mock.patch.object(guard.signal, 'signal'), \
                    mock.patch.object(guard.tempfile, 'mkdtemp', return_value=work), \
                    mock.patch.object(guard.subprocess, 'Popen', return_value=worker), \
                    mock.patch.object(guard.shutil, 'rmtree', side_effect=PermissionError('injected cleanup failure')), \
                    mock.patch.object(pathlib.Path, 'replace') as publish:
                with self.assertRaisesRegex(PermissionError, 'injected cleanup failure'):
                    guard.main()
                publish.assert_not_called()
            self.assertFalse((directory / 'result.json').exists())

    def test_duplicate_unfinished_call(self):
        trace = (
            '41 connect(4, {sa_family=AF_INET, sin_addr=inet_addr("192.0.2.1")}, 16 <unfinished ...>\n'
            '41 connect(4, {sa_family=AF_INET, sin_addr=inet_addr("127.0.0.1")}, 16 <unfinished ...>\n'
            '41 <... connect resumed>) = 0'
        )
        with self.assertRaisesRegex(ValueError, 'Duplicate unfinished network syscall'):
            guard.check_trace(trace)

    def test_trace_reader_rejects_partial_final_record(self):
        trace = '41 connect(4, {sa_family=AF_INET, sin_addr=inet_addr("127.0.0.1")}, 16) = 0\n41 connec'
        for suffix in ('', '\r'):
            with self.subTest(suffix=suffix), \
                    mock.patch.object(guard.subprocess, 'run', return_value=mock.Mock(returncode=0)), \
                    mock.patch.object(pathlib.Path, 'open', return_value=io.StringIO(trace + suffix, newline='')) as opened:
                with self.assertRaisesRegex(ValueError, 'partial record'):
                    guard.trace(pathlib.Path('/unused'), ['probe'])
                opened.assert_called_once_with(newline='')

    def test_incomplete(self):
        with self.assertRaisesRegex(ValueError, 'Incomplete network trace'):
            guard.check_trace('41 connect(4,  <unfinished ...>')


if __name__ == '__main__':
    unittest.main()
