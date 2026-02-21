#![allow(unsafe_code)]
#![allow(dead_code)]

use core::sync::atomic::{AtomicBool, Ordering};
use stm32g4xx_hal::stm32::{DMA1, DMAMUX};

const BUF_LEN: usize = 8;

pub static NEW_DATA: AtomicBool = AtomicBool::new(false);

pub struct MonitorData {
    pub temperature_c: f32,
    pub vbus_mv: f32,
}

pub struct Dma {
    dma: DMA1,
    adc1_buf: &'static [u16; BUF_LEN],
    adc2_buf: &'static [u16; BUF_LEN],
}

impl Dma {
    /// Set up circular DMA for both monitoring ADC channels.
    /// `adc1_dr` and `adc2_dr` are the addresses of the ADC data registers,
    /// obtained from `adc1.dr_addr()` and `adc2.dr_addr()`.
    pub fn new(dma: DMA1, dmamux: &DMAMUX, adc1_dr: u32, adc2_dr: u32) -> Self {
        let adc1_buf = cortex_m::singleton!(: [u16; BUF_LEN] = [0; BUF_LEN]).unwrap();
        let adc2_buf = cortex_m::singleton!(: [u16; BUF_LEN] = [0; BUF_LEN]).unwrap();


        // DMAMUX: DMA1 ch1 → ADC1 regular (id=5), ch2 → ADC2 regular (id=36)
        dmamux.ccr(0).write(|w| unsafe { w.dmareq_id().bits(5)  });
        dmamux.ccr(1).write(|w| unsafe { w.dmareq_id().bits(36) });

        setup_channel(&dma.ch1(), adc1_dr, adc1_buf.as_ptr() as u32, BUF_LEN, true);
        setup_channel(&dma.ch2(), adc2_dr, adc2_buf.as_ptr() as u32, BUF_LEN,false);

        let dma = Self { dma, adc1_buf, adc2_buf };

        dma
    }

    /// Call from DMA1_CH1 transfer-complete interrupt handler.
    pub fn on_transfer_complete(&self) {
        // Clear TCIF1 (bit 1 of IFCR)
        self.dma.ifcr().write(|w| w.ctcif1().set_bit());
        NEW_DATA.store(true, Ordering::Release);
    }

    /// Call from idle task. Returns averaged monitor readings if new data available.
    pub fn read_monitor(&self) -> Option<MonitorData> {
        if NEW_DATA.swap(false, Ordering::Acquire) {
            let temp = self.adc1_buf.iter().map(|&x| x as u32).sum::<u32>() / BUF_LEN as u32;
            let vbus = self.adc2_buf.iter().map(|&x| x as u32).sum::<u32>() / BUF_LEN as u32;

            Some(MonitorData {
                temperature_c: raw_to_temperature(temp),
                vbus_mv:       raw_to_vbus_mv(vbus),
            })
        } else {
            None
        }
    }

    /// Stop both DMA channels.
    pub fn stop(&self) {
        self.dma.ch1().cr().modify(|_, w| w.en().clear_bit());
        self.dma.ch2().cr().modify(|_, w| w.en().clear_bit());
    }
}

/// Convert raw ADC count to temperature in °C.
/// Replace transfer function with your actual NTC or sensor circuit.
fn raw_to_temperature(raw: u32) -> f32 {
    let volts = (raw as f32 / 4095.0) * 3.3;
    volts * 100.0 // placeholder
}

/// Convert raw ADC count to bus voltage in mV.
/// Adjust DIVIDER_RATIO to match your hardware voltage divider.
fn raw_to_vbus_mv(raw: u32) -> f32 {
    const DIVIDER_RATIO: f32 = 11.0; // e.g. 10k + 1k divider
    (raw as f32 / 4095.0) * 3300.0 * DIVIDER_RATIO
}

fn setup_channel(
    ch: &stm32g4xx_hal::stm32::dma1::CH,
    par: u32,
    mar: u32,
    len: usize,
    tcie: bool,
) {
    ch.cr().modify(|_, w| w.en().clear_bit());
    while ch.cr().read().en().bit_is_set() {}

    ch.par().write(|w| unsafe { w.pa().bits(par) });
    ch.mar().write(|w| unsafe { w.ma().bits(mar) });
    ch.ndtr().write(|w| unsafe { w.ndt().bits(len as u16) });

    ch.cr().write(|w|
        w.msize().bits16()
            .psize().bits16()
            .minc().set_bit()
            .circ().set_bit()
            .tcie().bit(tcie)
            .en().set_bit()
    );
}