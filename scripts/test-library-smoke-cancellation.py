"""Exercise the cold journey interrupt boundary without a native runtime."""
import importlib.util
import pathlib
import tempfile
import unittest
from unittest import mock


class CancellationTests(unittest.TestCase):
    def test_interrupt_in_cold_diagnostics_deletes_cold_session(self):
        path = pathlib.Path(__file__).with_name('library-smoke.py')
        spec = importlib.util.spec_from_file_location('library', path)
        library = importlib.util.module_from_spec(spec)
        with tempfile.TemporaryDirectory() as work:
            with mock.patch.dict('os.environ', {'HRUNGNIR_LIBRARY_RUN_DIR': work,
                                               'XDG_DATA_HOME': str(path.parents[1] / 'var/test-source')}):
                spec.loader.exec_module(library)
            driver = mock.Mock()
            driver.WEBDRIVER = 'http://source'
            driver.start_app.side_effect = RuntimeError('cold startup')
            driver.execute.side_effect = KeyboardInterrupt
            cold = pathlib.Path(work).resolve()
            library.ROOT = cold.parent
            library.DATA = cold.parent / 'source'
            with mock.patch.object(pathlib.Path, 'is_relative_to', return_value=True), \
                    mock.patch.dict('os.environ', {'HRUNGNIR_LIBRARY_SECOND_WEBDRIVER_URL': 'http://cold',
                                                   'HRUNGNIR_LIBRARY_SECOND_XDG_DATA_HOME': str(cold)}), \
                    mock.patch.object(library, 'smoke', driver):
                def stop(**kwargs):
                    if kwargs:
                        self.assertEqual(driver.WEBDRIVER, 'http://cold')
                        self.assertEqual(kwargs, {'timeout': 2})

                driver.stop_app.side_effect = stop
                with self.assertRaises(KeyboardInterrupt):
                    library.read_restored_discussion(None)
                self.assertEqual(driver.stop_app.call_args_list, [mock.call(), mock.call(timeout=2)])
                self.assertEqual(driver.WEBDRIVER, 'http://source')


if __name__ == '__main__':
    unittest.main()
