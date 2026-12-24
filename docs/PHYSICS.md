# Physics models and assumptions

## RF propagation

The analytical engine implements Friis free-space loss and an optional two-ray ground-reflection approximation. A seeded Rician mode adds a specular component, complex Gaussian scattering and log-normal shadowing.

The Rician and two-ray modes are useful for fast statistical coverage, training and regression. They are not substitutes for site-specific ray tracing.

## Noise and receiver chain

Thermal noise has the one-sided power spectral density `N0 = k (T + 290 (F - 1))` (Boltzmann's constant, antenna noise temperature `T`, linear noise factor `F` defined at the IEEE reference of 290 K). It equals `k T F` when `T` is 290 K. Two bandwidths matter:

- the occupied bandwidth `B = min(emitter bandwidth, sample rate)`. The exported `thermal_noise_dbm = 10 log10(1000 N0 B)` and `snr_db = received_power_dbm - thermal_noise_dbm` are referred to it;
- the sampled bandwidth `fs`. Complex I/Q samples carry white noise of power `N0 fs`, so the ratio of signal power to total noise power in the samples is `snr_db - 10 log10(fs / B)`.

The signal power is the average over the capture window, including the off time of a pulse train.

The reference receiver applies, in this order:

1. deterministic AGC that sets the expected total RMS (signal plus noise) to `agc_target_rms`, preserving the SNR;
2. oscillator ppm error;
3. phase-noise random walk;
4. additive complex Gaussian noise;
5. I/Q gain and phase imbalance;
6. bounded ADC quantization.

## Layered media

`propagate_stack` computes coherent plane-wave transmission through planar slabs, with all multiple reflections (Airy recursion, `exp(+j omega t)` convention). The first and last layers are semi-infinite; their thickness is a reference distance. The tangential wavenumber `kx = Re(k0) sin(theta)` is the same in every layer and `kz = sqrt(k^2 - kx^2)` takes the decaying branch, so total internal reflection and conductive media are handled. The returned gain is an E-field amplitude ratio, not a transmitted power fraction.

Validation: closed-form quarter-wave, half-wave, oblique Airy, critical-angle and Fresnel cases in `tests/layered_media.rs`.

Limits: planar, homogeneous, isotropic layers and a single plane wave.

`fresnel_coefficients` uses the same complex wavenumbers, so a single interface agrees with the stack.

## Orbit propagation

Pass prediction and the native orbit backend run SGP4 with WGS-72 constants, the convention TLE and OMM mean elements are fitted with. `from_tle` and `from_omm` keep the WGS-84 mode of the underlying library.

## Doppler

One-way RF links use relative radial velocity divided by wavelength. Monostatic radar uses the round-trip factor of two.

## Radar

The monostatic radar power estimate follows the classical radar range equation with explicit transmit power, transmit / receive gain, wavelength, target RCS, range to the fourth power, and system losses.

Range resolution is approximated by `c/(2B)`. Radial-velocity resolution uses wavelength and coherent processing time. ULA angular resolution is an aperture approximation and should not be interpreted as a calibrated estimator covariance.

The C-UAS sensor frame simulates one dwell of that solution. The radar cross-section follows Swerling I (exponential around the target mean), ideal coherent integration multiplies the SNR by the time-bandwidth product `B T`, and range, radial velocity and angle receive Gaussian errors of standard deviation `resolution / sqrt(2 SNR)` (angles further divided by a monopulse slope of 1.6), held at one cell or less below 0 dB. `snr_db` stays referred to the bandwidth before integration. No detection threshold is applied. `radar_truth.json` remains noise-free, and `rf_burstiness` and `angular_rate_dps` are scenario inputs rather than measurements.

## Sensing target RCS

TR 38.901 clause 7.9.2 writes the radar cross-section as `sigma_M sigma_D sigma_S`.

* Aspect independent targets (small UAV, human model 1): `10 lg(sigma_M sigma_D) = 10 lg(sigma_M) - 3 sin(beta/2)`, `beta` being the angle between the directions to the transmitter and to the receiver.
* Aspect dependent targets: the bisector of those directions selects a lobe by zenith and azimuth. The lobe value is `G_max - min(min(12((theta-theta_c)/theta_3dB)^2, sigma_max) + min(12((phi-phi_c)/phi_3dB)^2, sigma_max), sigma_max)`; roof and bottom lobes have no azimuth term. The bistatic value is `max(lobe - k1 sin(k2 beta/2) + 5 log10(cos(beta/2)), G_max - sigma_max)`.
* Fluctuation: `10 lg(sigma_S)` is Gaussian with standard deviation `s` and mean `-ln(10) s^2 / 20`, which gives a unit linear mean, and is truncated at the mean plus `3 s`.

The tables and formulas follow the Sionna RT 2.2.1 implementation, against which the tests compare `sigma_M sigma_D`. They have not yet been checked line by line against the ETSI publication.

## Irregular terrain

`itm_point_to_point` translates the point-to-point mode of the NTIA Irregular Terrain Model. The profile gives the horizons, effective antenna heights and the terrain irregularity `delta h`; the reference attenuation is then a line-of-sight, diffraction or troposcatter value, and the variability model adds the climate, time, location and situation statistics. The basic transmission loss is that attenuation plus `32.45 + 20 log10(f/MHz) + 20 log10(d/km)` dB, between isotropic antennas.

The inputs are limited to antenna heights of 0.5 m to 3000 m, 20 MHz to 20 GHz and a sea level refractivity of 250 to 400 N-units. The tests compare the result with the NTIA C++ implementation on 400 random paths, to a relative difference of 1e-6, and with the test vectors NTIA publishes.

## Micro-Doppler

For rotating targets, the reference model derives rotor-tip speed from rotor radius and RPM, applies a simple rotor-plane aspect weighting, and converts the result to a round-trip Doppler span. `doppler_spread_hz` is the one-sided maximum tip Doppler shift, so blade returns occupy plus or minus that value around the body line. This is deliberately a compact model: blade scattering, blade flex, harmonics, body/rotor occlusion and calibrated aspect-dependent RCS require a high-fidelity electromagnetic backend or measurement calibration.

The `micro-doppler` time signal is separate from this. It adds to a body of magnitude 1 the echo of each blade, `a int_r1^r2 exp(j k q l) dl / (r2 - r1) = a sinc(k q (r2 - r1)/2) exp(j k q (r1 + r2)/2)`, with `k = 4 pi / lambda` and `q = cos(el) cos(theta - az)`, or of five points per wing with fixed random phases, `q = +-cos(el) sin(az) cos(psi) + sin(el) sin(psi)`, `psi = A cos(2 pi f t)`. Far field, no occlusion, amplitudes given as inputs.

A scene radar with a `detection` block applies cell-averaging CFAR to each dwell: the cell under test is `|sqrt(S) + n|^2` with unit complex Gaussian noise `n` and `S` the integrated SNR of the dwell, compared with `alpha` times the mean of `N` exponential noise cells, `alpha = N (Pfa^(-1/N) - 1)`. Averaged over the Swerling I fluctuation, `Pd = (1 + alpha/(N (1 + S_mean)))^-N`. No clutter and no straddling loss.

## Spectrograms

`PSD[k] = |X[k]|^2 / (fs sum w^2)` for a periodic Hann window, in dB relative to full scale squared per hertz; noise bandwidth `1.5 fs / N`. Reassignment (Auger and Flandrin, 1995): with `X_th` and `X_dh` the transforms with the window times time and with its derivative, a value moves to time `t + Re(X_th / X_h)` and angular frequency `w - Im(X_dh / X_h)`.

## OFDM modulation and bit error rate

`x(t) = N^-1/2 sum_k a_k exp(j 2 pi f_k (t - T_cp))` over one symbol of duration `T_cp + 1/df`, with `f_k = (k - floor(N/2)) df` and unit mean power symbols `a_k`. For Gray square M-QAM in white noise each axis is an independent PAM signal of `sqrt(M)` levels with noise variance `N0/2`; the bit error rate is the sum, over sent and decided levels, of the probability of the decision region times the number of differing bits. `Eb` excludes the cyclic prefix energy. `Q` uses a fit with fractional error below 1.2e-7.

## Coverage maps

Each grid point is one link budget: to a copy of the template receiver moved there (emission coverage), or from the moved emitter to the fixed receiver (reception coverage). The best server is the emitter with the highest received power P (dBm), then SNR = P - N and SINR = P - 10 log10(10^(N/10) + sum b_k 10^(P_k/10)), with N the thermal noise (dBm) in min(emitter bandwidth, sample rate) and b_k the share of the band of emitter k inside it (flat spectrum). With a terrain grid the antenna height is above the ground, corrected for the curvature of the Earth under the East-North plane.

## 5G / OFDM ISAC

The ISAC layer derives sensing observables from carrier frequency, occupied bandwidth, subcarrier spacing, coherent OFDM symbol count and array aperture. The coherent time assumes the NR normal cyclic prefix, `15 symbols / (14 subcarrier spacing)`. The Rust implementation is intentionally waveform-level analytical physics, not a complete 3GPP RAN simulator.

5G-LENA can be used to provide realistic NR configuration and network dynamics, while Sionna RT can provide site-specific radio propagation. Neither is required by the core.

## Terrain and sensing targets in scenarios

The geodetic height of each end of a link is obtained from its ENU position through ECEF, so a distant point sits higher than its tangent-plane `z` by about `d^2 / 2R`. The antenna height above ground is that height minus the bilinearly interpolated terrain. The profile follows the straight East-North line with samples at most one grid spacing apart. The link loss relative to free space is `A = L_ITM - L_fs`; it replaces the propagation term, so the radar equation applies `2A`.

With a sensing model, the truth uses `sigma_M sigma_D` for the monostatic direction and the simulated dwell multiplies it by one log-normal `sigma_S` draw.

## Buildings

The direct ray is attenuated by the Bullington loss of the roof edges it passes (ITU-R P.526 clause 4.5.1). Without a terrain grid the ground is the plane z = 0, which does not obstruct, and the Earth is flat. With one, the ground points of the profile below the link join the roof edges in the same construction, heights are altitudes, buildings stand on the mean ground below their corners, and each obstacle at distance d of a path of length L is raised by d (L - d) / (2 a_e), a_e = 4/3 × 6371 km. The spherical-Earth term of the delta-Bullington method (clause 4.5.2) is not added, so long smooth paths are better served by the ITM. A wall contributes when both ends are on the same side, the image ray meets the wall below the roof and neither leg is obstructed. Its amplitude relative to the direct ray is `Gamma d / d_r` and its phase `-2 pi (d_r - d) / lambda`. A vertical antenna field is taken as TE to the vertical wall, a horizontal one as TM. Materials follow ITU-R P.2040: `eps' = a f^b`, `sigma = c f^d`, `f` in GHz.
