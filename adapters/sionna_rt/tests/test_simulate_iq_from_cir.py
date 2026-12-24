"""Closed-form checks of the CIR to I/Q conversion (needs numpy, not Sionna)."""
from __future__ import annotations

import json
import sys
import unittest
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from simulate_iq_from_cir import build_capture  # noqa: E402

SCENARIO = HERE.parents[2] / 'examples' / 'scenarios' / 'sigint_urban.json'
SAMPLES = 16384


def scenario(waveform, tx_power_dbm=30.0):
    """Impairment-free urban scenario with a very strong link unless stated."""
    data = json.loads(SCENARIO.read_text())
    data['sigint_job']['samples'] = SAMPLES
    emitter, receiver = data['emitters'][0], data['receivers'][0]
    emitter.update(waveform=waveform, tx_power_dbm=tx_power_dbm)
    emitter['antenna'].update(gain_dbi=0.0, cable_loss_db=0.0, polarization_loss_db=0.0)
    receiver['antenna'].update(gain_dbi=0.0, cable_loss_db=0.0, polarization_loss_db=0.0)
    receiver.update(oscillator_ppm=0.0, phase_noise_rad_std=0.0, iq_gain_imbalance_db=0.0,
                    iq_phase_imbalance_deg=0.0, adc_bits=16)
    return data


def cir(data, paths, **extra):
    """CIR artifact from (coefficient, delay_s, doppler_hz) tuples."""
    coefficients, delays, doppler = zip(*paths)
    out = {
        'schema_version': 'spectra-sim-sionna-cir-v1',
        'frequency_hz': data['emitters'][0]['center_frequency_hz'],
        'coefficients_real': [[[[[[complex(c).real] for c in coefficients]]]]],
        'coefficients_imag': [[[[[[complex(c).imag] for c in coefficients]]]]],
        'delays_s': [[list(delays)]],
        'doppler_hz': [[list(doppler)]],
    }
    out.update(extra)
    return out


def samples(payload):
    return np.array([s['i'] + 1j * s['q'] for s in payload['samples']])


def tone(offset_hz):
    return {'kind': 'continuous_tone', 'offset_hz': offset_hz}


class CirToIqTests(unittest.TestCase):
    def test_path_doppler_shifts_the_tone(self):
        data = scenario(tone(31250.0))
        fs = data['receivers'][0]['sample_rate_hz']
        shift = 40 * fs / SAMPLES
        y = samples(build_capture(data, cir(data, [(1e-3, 0.0, shift)])))
        peak = np.fft.fftfreq(SAMPLES, 1 / fs)[np.argmax(np.abs(np.fft.fft(y)))]
        self.assertAlmostEqual(peak, 31250.0 + shift, delta=fs / SAMPLES / 2)

    def test_fractional_sample_delay_is_kept(self):
        data = scenario(tone(31250.0))
        fs = data['receivers'][0]['sample_rate_hz']
        direct = samples(build_capture(data, cir(data, [(1e-3, 0.0, 0.0)])))
        delayed = samples(build_capture(data, cir(data, [(1e-3, 0.4 / fs, 0.0)])))
        expected = np.exp(-2j * np.pi * 31250.0 * 0.4 / fs)
        np.testing.assert_allclose(delayed[1:] / direct[1:], expected, atol=1e-3)
        # Nothing has arrived yet at t = 0: only receiver noise remains.
        self.assertLess(abs(delayed[0]), 1e-3)

    def test_noise_level_follows_the_link_budget(self):
        # One flat path: SNR over fs is P_tx |a|^2 / (k T F fs).
        data = scenario(tone(31250.0))
        receiver = data['receivers'][0]
        fs = receiver['sample_rate_hz']
        receiver_k = 290.0 * (10 ** (receiver['noise_figure_db'] / 10) - 1.0)
        noise_w = 1.380649e-23 * (data['environment']['temperature_k'] + receiver_k) * fs
        data['emitters'][0]['tx_power_dbm'] = 10 * np.log10(noise_w * 1000) + 3.0 + 60.0
        y = samples(build_capture(data, cir(data, [(1e-3, 0.0, 0.0)])))
        signal = abs(np.mean(y * np.exp(-2j * np.pi * 31250.0 * np.arange(SAMPLES) / fs))) ** 2
        total = np.mean(abs(y) ** 2)
        self.assertAlmostEqual(10 * np.log10(signal / (total - signal)), 3.0, delta=0.2)
        self.assertAlmostEqual(np.sqrt(total), receiver['agc_target_rms'], delta=0.005)

    def test_antenna_losses_and_isotropic_gain_change_the_link(self):
        data = scenario(tone(31250.0))
        receiver = data['receivers'][0]
        fs = receiver['sample_rate_hz']
        noise_w = (1.380649e-23 * data['environment']['temperature_k'] * fs
                   * 10 ** (receiver['noise_figure_db'] / 10))
        data['emitters'][0]['tx_power_dbm'] = 10 * np.log10(noise_w * 1000) + 60.0
        data['emitters'][0]['antenna'].update(gain_dbi=10.0, cable_loss_db=4.0)
        path = [(1e-3, 0.0, 0.0)]

        def snr_db(artifact):
            y = samples(build_capture(data, artifact))
            ref = np.exp(-2j * np.pi * 31250.0 * np.arange(SAMPLES) / fs)
            signal = abs(np.mean(y * ref)) ** 2
            return 10 * np.log10(signal / (np.mean(abs(y) ** 2) - signal))

        # A directive Sionna pattern already holds the gain; only losses apply.
        self.assertAlmostEqual(snr_db(cir(data, path, tx_pattern='tr38901')), -4.0, delta=0.3)
        self.assertAlmostEqual(snr_db(cir(data, path, tx_pattern='iso')), 6.0, delta=0.2)

    def test_mismatched_inputs_are_rejected(self):
        data = scenario(tone(0.0))
        wrong_frequency = cir(data, [(1e-3, 0.0, 0.0)])
        wrong_frequency['frequency_hz'] *= 2
        wrong_doppler = cir(data, [(1e-3, 0.0, 0.0)])
        wrong_doppler['doppler_hz'] = [[[0.0, 1.0]]]
        nothing_arrives = cir(data, [(1e-3, 1.0, 0.0)])
        aliased = cir(data, [(1e-3, 0.0, data['receivers'][0]['sample_rate_hz'])])
        for artifact in (wrong_frequency, wrong_doppler, nothing_arrives, aliased):
            with self.assertRaises(SystemExit):
                build_capture(data, artifact)


if __name__ == '__main__':
    unittest.main()
