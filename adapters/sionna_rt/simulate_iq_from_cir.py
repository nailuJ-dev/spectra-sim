#!/usr/bin/env python3
"""Turn a Sionna RT CIR artifact plus a spectra-sim scenario into bounded raw I/Q JSON."""
from __future__ import annotations
import argparse,json,math,sys
from pathlib import Path
import numpy as np
K=1.380_649e-23
R=50.0


def find(items, key):
    for item in items:
        if item.get('id')==key: return item
    raise SystemExit(f'missing entity {key}')


def waveform(kind, t, w, bandwidth):
    typ=w['kind']
    if typ=='continuous_tone': return np.exp(1j*2*np.pi*w['offset_hz']*t)
    if typ=='pulse_train':
        gate=((t*w['pulse_repetition_hz'])%1.0)<=w['duty_cycle']
        return gate.astype(np.float64)*np.exp(1j*2*np.pi*w['offset_hz']*t)
    if typ=='ofdm':
        n=int(w['subcarriers']); spacing=float(w['subcarrier_spacing_hz'])
        if n<=0 or n>4096 or n*spacing>bandwidth*1.25: raise SystemExit('invalid OFDM dimensions')
        center=(n-1)/2
        out=np.zeros_like(t,dtype=np.complex128)
        for k in range(n):
            freq=(k-center)*spacing
            phase=((k*0x9E3779B9)%65521)/65521*2*np.pi
            out += np.exp(1j*(2*np.pi*freq*t+phase))
        return out/math.sqrt(n)
    raise SystemExit(f'unsupported waveform {typ}')


def antenna_gain_db(emitter, receiver, cir):
    """Scenario antenna terms that the Sionna coefficients do not include.

    Cable and polarization losses always apply. ``gain_dbi`` applies only to a
    side traced with the isotropic pattern, otherwise it would count twice.
    """
    total=0.0
    for entity,key in ((emitter,'tx_pattern'),(receiver,'rx_pattern')):
        antenna=entity['antenna']
        total-=float(antenna['cable_loss_db'])+float(antenna['polarization_loss_db'])
        if cir.get(key)=='iso': total+=float(antenna['gain_dbi'])
    return total


def build_capture(scenario, cir):
    job=scenario.get('sigint_job') or {}; emitter=find(scenario['emitters'],job.get('emitter_id')); receiver=find(scenario['receivers'],job.get('receiver_id'))
    count=int(job.get('samples',0))
    if not 1<=count<=16384: raise SystemExit('sample count out of range')
    carrier=float(emitter['center_frequency_hz'])
    if not math.isclose(float(cir['frequency_hz']),carrier,rel_tol=1e-9):
        raise SystemExit('CIR frequency differs from the emitter center frequency')
    fs=float(receiver['sample_rate_hz']); t=np.arange(count,dtype=np.float64)/fs
    bandwidth=float(emitter['bandwidth_hz'])
    real=np.asarray(cir['coefficients_real'],dtype=np.float64); imag=np.asarray(cir['coefficients_imag'],dtype=np.float64)
    a=(real+1j*imag)[0,0,0,0,:,0]; delays=np.asarray(cir['delays_s'],dtype=np.float64)[0,0]
    while delays.ndim>1: delays=delays[0]
    if 'doppler_hz' in cir:
        doppler=np.asarray(cir['doppler_hz'],dtype=np.float64)[0,0]
        while doppler.ndim>1: doppler=doppler[0]
    else:
        print('warning: CIR has no doppler_hz; paths are treated as static',file=sys.stderr)
        doppler=np.zeros_like(delays)
    if not a.shape==delays.shape==doppler.shape: raise SystemExit('CIR path arrays differ in length')
    # Sionna pads unused path slots with a negative delay.
    valid=np.isfinite(delays)&(delays>=0)&np.isfinite(doppler)&np.isfinite(a.real)&np.isfinite(a.imag)
    a=a[valid]; delays=delays[valid]; doppler=doppler[valid]
    if len(a)==0: raise SystemExit('CIR contains no finite path')

    wave=emitter['waveform']
    shifts=doppler+carrier*float(receiver['oscillator_ppm'])*1e-6
    if wave['kind']=='ofdm': highest=(int(wave['subcarriers'])-1)/2*float(wave['subcarrier_spacing_hz'])+np.max(np.abs(shifts))
    else: highest=np.max(np.abs(float(wave['offset_hz'])+shifts))
    if highest>fs/2: raise SystemExit('signal frequency exceeds the Nyquist limit of the sample rate')

    # The emitter power is the average over the capture window.
    kind=emitter['waveform']['kind']
    reference_rms=float(np.sqrt(np.mean(np.abs(waveform(kind,t,emitter['waveform'],bandwidth))**2)))
    if reference_rms<=1e-6: raise SystemExit('waveform produced no measurable power in the capture window')
    # Coefficients already hold the carrier phase exp(-j 2 pi f tau) and the
    # Sionna antenna patterns. Each path delays the baseband waveform exactly and
    # rotates it at its own Doppler shift.
    y=np.zeros(count,dtype=np.complex128)
    for coefficient,delay,shift in zip(a,delays,doppler):
        arrived=t>=delay
        if not arrived.any(): continue
        echo=waveform(kind,t[arrived]-delay,emitter['waveform'],bandwidth)
        y[arrived]+=coefficient*echo*np.exp(1j*2*np.pi*shift*t[arrived])
    tx_w=10**((float(emitter['tx_power_dbm'])-30)/10)
    y*=math.sqrt(tx_w)*10**(antenna_gain_db(emitter,receiver,cir)/20)/reference_rms
    signal_w=float(np.mean(np.abs(y)**2))
    if not signal_w>0: raise SystemExit('channel produced no measurable power in the capture window')

    # White noise k(T + 290 (F - 1)) over the sampled bandwidth; the AGC levels signal plus noise.
    noise_factor=10**(float(receiver['noise_figure_db'])/10)
    noise_w=K*(float(scenario['environment']['temperature_k'])+290.0*(noise_factor-1.0))*fs
    target=float(receiver['agc_target_rms'])
    agc=target/math.sqrt(signal_w+noise_w)
    y*=agc
    rng=np.random.default_rng(int(scenario['seed']))
    noise_std=agc*math.sqrt(noise_w/2)
    noise=rng.normal(0,noise_std,count)+1j*rng.normal(0,noise_std,count)
    cfo=carrier*float(receiver['oscillator_ppm'])*1e-6
    phase_walk=np.cumsum(rng.normal(0,float(receiver['phase_noise_rad_std']),count))
    # Match the Rust core ordering: carrier/CFO and phase noise act on the
    # signal, then receiver thermal noise is added, then IQ imbalance acts on
    # the complete complex baseband.
    y=y*np.exp(1j*(2*np.pi*cfo*t+phase_walk))+noise
    gain_root=math.sqrt(10**(float(receiver['iq_gain_imbalance_db'])/20))
    half=math.radians(float(receiver.get('iq_phase_imbalance_deg',0.0)))/2
    ci,si=math.cos(half),math.sin(half)
    y=gain_root*(y.real*ci+y.imag*si)+1j*((y.imag*ci+y.real*si)/gain_root)
    bits=int(receiver['adc_bits']); qmax=(1<<(bits-1))-1
    i=np.round(np.clip(y.real,-0.999999,0.999999)*qmax)/qmax; q=np.round(np.clip(y.imag,-0.999999,0.999999)*qmax)/qmax
    return {
        'id':f"sionna-{emitter['id']}-{receiver['id']}-{scenario['timestamp_ms']}",
        'timestamp_ms':int(scenario['timestamp_ms']),
        'sample_rate_hz':fs,
        'center_frequency_hz':carrier,
        'full_scale_v':float(receiver['full_scale_v']),
        'adc_bits':bits,
        'samples':[{'i':float(a),'q':float(b)} for a,b in zip(i,q)],
    }


def main():
    ap=argparse.ArgumentParser(); ap.add_argument('--scenario',required=True); ap.add_argument('--cir',required=True); ap.add_argument('--out',required=True); args=ap.parse_args()
    payload=build_capture(json.loads(Path(args.scenario).read_text()),json.loads(Path(args.cir).read_text()))
    out=Path(args.out); out.parent.mkdir(parents=True,exist_ok=True); out.write_text(json.dumps(payload,indent=2))

if __name__=='__main__': main()
