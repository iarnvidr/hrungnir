"""Exercise guarded startup and cancellation without native dependencies."""
import contextlib
import importlib.util
import pathlib
import subprocess
import tempfile
import unittest
from unittest import mock

spec = importlib.util.spec_from_file_location('supervisor', pathlib.Path(__file__).with_name('library-smoke-supervisor.py'))
supervisor = importlib.util.module_from_spec(spec)
spec.loader.exec_module(supervisor)


class CancellationTests(unittest.TestCase):
    def test_driver_startup_unwinds_on_marker(self):
        driver = mock.Mock()
        driver.poll.return_value = None
        cleanup = mock.Mock()
        with tempfile.TemporaryDirectory() as work, mock.patch.object(supervisor.urllib.request, 'build_opener') as build:
            marker = pathlib.Path(work) / '.cancelled'

            def open_status(*args, **kwargs):
                marker.touch()
                raise OSError('not ready')

            build.return_value.open.side_effect = open_status
            with self.assertRaises(supervisor.StartupCancelled), contextlib.ExitStack() as stack:
                def spawn(*args):
                    stack.callback(cleanup, driver)
                    return driver

                supervisor.start_driver({}, spawn, [1234, 1235], marker)
            cleanup.assert_called_once_with(driver)

    def test_journey_gets_interrupt_and_grace_before_driver_cleanup(self):
        for graceful in (True, False):
            with self.subTest(graceful=graceful):
                events = mock.Mock()
                events.poll.return_value = None
                events.wait.side_effect = None if graceful else subprocess.TimeoutExpired('journey', 5)
                marker = mock.Mock()
                with contextlib.ExitStack() as stack:
                    stack.callback(events.stop_driver)
                    self.assertEqual(supervisor.wait_for_journey(events, marker), 130)
                self.assertEqual(events.mock_calls, [mock.call.poll(), mock.call.send_signal(supervisor.signal.SIGINT),
                                                     mock.call.wait(timeout=5), mock.call.stop_driver()])


if __name__ == '__main__':
    unittest.main()
