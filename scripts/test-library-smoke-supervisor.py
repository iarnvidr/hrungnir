"""Exercise production supervisor cleanup without native dependencies."""
import http.client
import importlib.util
import pathlib
import subprocess
import tempfile
import time
import unittest
from unittest import mock

spec = importlib.util.spec_from_file_location('supervisor', pathlib.Path(__file__).with_name('library-smoke-supervisor.py'))
supervisor = importlib.util.module_from_spec(spec)
spec.loader.exec_module(supervisor)


class CancellationTests(unittest.TestCase):
    def exercise_main(self, *, cancel_during_status=False, forced=False, invalid_status=False):
        with tempfile.TemporaryDirectory() as work:
            root = pathlib.Path(work)
            (root / 'profiles').mkdir()
            marker = root / '.cancelled'
            events = []
            profiles = []

            def spawn(command, *, env, start_new_session):
                self.assertTrue(start_new_session)
                process = mock.Mock()
                process.poll.return_value = None
                label = f'driver-{command[2]}' if command[0] == 'tauri-driver' else 'journey'
                process.label = label
                if label != 'journey':
                    profiles.append(pathlib.Path(env['XDG_DATA_HOME']))
                else:
                    marker.touch()
                    process.send_signal.side_effect = lambda sig: events.append(('signal', sig))

                    def wait(*, timeout):
                        events.append(('wait', timeout))
                        if forced:
                            raise subprocess.TimeoutExpired(command, timeout)
                        return 130

                    process.wait.side_effect = wait
                return process

            nested = b'[' * (supervisor.sys.getrecursionlimit() + 10)
            statuses = iter([http.client.IncompleteRead(b'{'), b'{"value":null}', b'[]',
                             nested + b'0' + b']' * len(nested)] if invalid_status else [])

            def read():
                if cancel_during_status:
                    marker.touch()
                    # No socket error or EOF: only the supervisor's wall clock can interrupt this.
                    time.sleep(4)
                    self.fail('status body was not interrupted')
                payload = next(statuses, b'{"value":{"ready":true}}')
                if isinstance(payload, Exception):
                    raise payload
                return payload

            response = mock.MagicMock()
            response.__enter__.return_value = response
            response.status = 200
            response.read.side_effect = read
            opener = mock.Mock()
            opener.open.return_value = response
            with (mock.patch.object(supervisor, 'ROOT', root),
                  mock.patch.object(supervisor.sys, 'argv', [supervisor.__file__, '--inside-display']),
                  mock.patch.dict(supervisor.os.environ, {'HRUNGNIR_LIBRARY_RUN_DIR': work}),
                  mock.patch.object(supervisor.shutil, 'which', return_value=True),
                  mock.patch.object(supervisor.subprocess, 'run'),
                  mock.patch.object(supervisor.subprocess, 'Popen', side_effect=spawn),
                  mock.patch.object(supervisor, 'allocate_ports', return_value=[1234, 1235, 1236, 1237]),
                  mock.patch.object(supervisor, 'owned_ports', return_value={1234, 1235, 1236, 1237}),
                  mock.patch.object(supervisor, 'stop', side_effect=lambda proc: events.append(('stop', proc.label))),
                  mock.patch.object(supervisor.urllib.request, 'build_opener', return_value=opener)):
                self.assertEqual(supervisor.main(), 130)
            self.assertTrue(profiles)
            self.assertFalse(any(path.exists() for path in profiles))
            return events

    def test_driver_status_deadline_unwinds_production_stack(self):
        self.assertEqual(self.exercise_main(cancel_during_status=True), [('stop', 'driver-1234')])

    def test_driver_retries_truncated_and_wrong_shaped_status(self):
        self.assertIn(('stop', 'journey'), self.exercise_main(invalid_status=True))

    def test_journey_grace_precedes_production_cleanup(self):
        for forced in (False, True):
            with self.subTest(forced=forced):
                self.assertEqual(self.exercise_main(forced=forced), [
                    ('signal', supervisor.signal.SIGINT), ('wait', 5), ('stop', 'journey'),
                    ('stop', 'driver-1236'), ('stop', 'driver-1234'),
                ])


if __name__ == '__main__':
    unittest.main()
