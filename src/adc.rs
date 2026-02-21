#![allow(unsafe_code)]
#![allow(dead_code)]

use stm32g4xx_hal::pac::adc1::isr::ADRDYW;
use stm32g4xx_hal::stm32::{ADC1, ADC2, ADC12_COMMON};

pub struct Adc1 {
    adc: ADC1,
    pub vref_cal: f32,
}

pub struct Adc2 {
    adc: ADC2,
}
impl Adc1 {
    pub fn jdr1(&self) -> f32 {
        let raw = self.adc.jdr1().read().jdata().bits() as i16;
        raw as f32 * CURRENT_SCALE
    }
}

impl Adc2 {
    pub fn jdr1(&self) -> f32 {
        let raw = self.adc.jdr1().read().jdata().bits() as i16;
        raw as f32 * CURRENT_SCALE
    }
}

// Adjust to match your shunt resistor and op-amp gain
// e.g. 1mΩ shunt, 20x gain, 3.3V ref, 12-bit ADC
const CURRENT_SCALE: f32 = 3.3 / (4096.0 * 0.003 * 20.0);
impl Adc1 {
    pub fn new(adc: ADC1) -> Self {
        Self { adc, vref_cal: 0.0 }
    }

    pub fn setup(&mut self, common: &ADC12_COMMON) {
        // Exit deep power down, enable voltage regulator
        self.adc.cr().modify(|_, w| w.deeppwd().clear_bit());
        common.ccr().modify(|_, w|
            // SAFETY: VREFEN and DMACFG are valid single-bit fields
            w.vrefen().set_bit().dmacfg().set_bit()
        );
        self.adc.cr().modify(|_, w| w.advregen().set_bit());
        while self.adc.cr().read().advregen().bit_is_clear() {}

        // Calibrate
        self.adc.cr().modify(|_, w| {
            w.adcal().set_bit().adcaldif().clear_bit() // single ended
        });
        while self.adc.cr().read().adcal().bit_is_set() {}

        self.calc_vref();

        // CFGR: DMA enabled, circular, injected queue disabled
        self.adc.cfgr().write(|w| {
            w.jqdis().set_bit()
                .dmaen().set_bit()
                .dmacfg().set_bit() // circular
        });
        self.adc.cfgr2().reset();

        // Sampling times: CH1 (I_A) = 2.5 cycles, CH8 (temp) = 24.5 cycles
        self.adc.smpr1().write(|w|
            // SAFETY: 0b000 = 2.5 cycles, 0b010 = 24.5 cycles, valid per RM
            w.smp1().cycles2_5().smp8().cycles24_5()
        );

        // Regular sequence: 8 conversions of CH8 (temperature)
        self.adc.sqr1().write(|w| unsafe {
            w.l().set(7)           // 8 conversions (L+1)
                .sq1().bits(8).sq2().bits(8)
                .sq3().bits(8).sq4().bits(8)
        });
        self.adc.sqr2().write(|w| unsafe {
            w.sq5().bits(8).sq6().bits(8)
                .sq7().bits(8).sq8().bits(8)
        });

        // Injected sequence: 2x CH1 (I_A), triggered by TIM1_TRGO
        self.adc.jsqr().write(|w| unsafe {
            // SAFETY: JEXTSEL=0b01001 (TIM1_TRGO), JEXTEN=0b01 (rising edge)
            w.jl().set(1)
                .jextsel().tim1_trgo()
                .jexten().rising_edge()
                .jsq1().bits(1).jsq2().bits(1)
        });

        // Regular trigger: TIM1_TRGO2, rising edge
        self.adc.cfgr().modify(|_, w|
            // SAFETY: EXTSEL=0b10011 (TIM1_TRGO2), EXTEN=0b01 (rising edge)
            w.ovrmod().set_bit()    // overwrite on overrun
                .extsel().tim1_trgo()
                .exten().rising_edge()
        );

        // Enable injected end-of-sequence interrupt
        self.adc.ier().modify(|_, w| w.jeosie().set_bit());
    }

    pub fn start(&mut self) {
        self.enable();
        self.adc.cr().modify(|_, w| {
            w.adstart().set_bit().jadstart().set_bit()
        });
    }

    pub fn clear_jeos(&self) {
        self.adc.isr().modify(|_, w| w.jeos().clear()); // w1c
    }

    /// Address of the data register, needed by DMA.
    pub fn dr_addr(&self) -> u32 {
        self.adc.dr().as_ptr() as u32
    }

    fn enable(&self) {
        if self.adc.cr().read().aden().bit_is_clear() {
            self.adc.isr().modify(|_, w| w.adrdy().bit(true)); // w1c clear
            self.adc.cr().modify(|_, w| w.aden().set_bit());
            while self.adc.isr().read().adrdy().bit_is_clear() {}
        }
    }

    fn calc_vref(&mut self) {
        const VREFINTCAL_MIN: u16 = 1570;
        const VREFINTCAL_MAX: u16 = 1734;
        const ADC_FAC_CAL_VOL: f32 = 3.0;
        const FLT_MAXCNT: f32 = 4095.0;
        const VREFINT_CAL_DEF: f32 = 1.212;
        const ADC_SMPLS: u16 = 128;

        // Save registers we're about to clobber
        let saved_smpr2 = self.adc.smpr2().read().bits();
        let saved_sqr1  = self.adc.sqr1().read().bits();
        let saved_cfgr  = self.adc.cfgr().read().bits();
        let saved_cfgr2 = self.adc.cfgr2().read().bits();
        let saved_ier   = self.adc.ier().read().bits();

        self.adc.smpr2().reset();
        self.adc.sqr1().reset();
        self.adc.cfgr().reset();
        self.adc.cfgr2().reset();
        self.adc.ier().reset();

        // Read factory Vrefint calibration value (calibrated at 3V)
        // SAFETY: This is a read-only factory calibration address defined in the STM32G4 reference manual
        let vref_cal: u16 = unsafe {
            core::ptr::read_volatile(0x1FFF_75AA as *const u16)
        };

        let vref_int = if (VREFINTCAL_MIN..=VREFINTCAL_MAX).contains(&vref_cal) {
            ADC_FAC_CAL_VOL * f32::from(vref_cal) / FLT_MAXCNT
        } else {
            VREFINT_CAL_DEF
        };

        self.enable();

        // Sample Vrefint (CH18) with long sampling time
        self.adc.smpr2().write(|w| w.smp18().cycles247_5() ); // 247.5 cycles
        self.adc.sqr1().write(|w| unsafe { w.sq1().bits(18) });

        let mut vref_sum: f32 = 0.0;
        for _ in 0..ADC_SMPLS {
            self.adc.cr().modify(|_, w| w.adstart().set_bit());
            while self.adc.isr().read().eoc().bit_is_clear() {}
            self.adc.isr().modify(|_, w| w.eoc().bit(true)); // w1c
            vref_sum += self.adc.dr().read().rdata().bits() as f32;
        }

        self.vref_cal = vref_int / ((vref_sum / f32::from(ADC_SMPLS)) / FLT_MAXCNT);
        defmt::info!("vref_cal: {}", self.vref_cal);

        // Restore registers
        self.adc.smpr2().write(|w| unsafe { w.bits(saved_smpr2) });
        self.adc.sqr1().write(|w|  unsafe { w.bits(saved_sqr1)  });
        self.adc.cfgr().write(|w|  unsafe { w.bits(saved_cfgr)  });
        self.adc.cfgr2().write(|w| unsafe { w.bits(saved_cfgr2) });
        self.adc.ier().write(|w|   unsafe { w.bits(saved_ier)   });
    }
}

impl Adc2 {
    pub fn new(adc: ADC2) -> Self {
        Self { adc }
    }

    pub fn setup(&self) {
        self.adc.cr().modify(|_, w| w.deeppwd().clear_bit());
        self.adc.cr().modify(|_, w| w.advregen().set_bit());
        while self.adc.cr().read().advregen().bit_is_clear() {}

        self.adc.cr().modify(|_, w| {
            w.adcal().set_bit().adcaldif().clear_bit()
        });
        while self.adc.cr().read().adcal().bit_is_set() {}

        self.adc.cfgr().write(|w| {
            w.jqdis().set_bit().dmaen().set_bit().dmacfg().set_bit()
        });
        self.adc.cfgr2().reset();

        // CH7 (I_B) = 2.5 cycles, CH2 (V_in) = 24.5 cycles
        self.adc.smpr1().write(|w|
            w.smp7().cycles2_5().smp2().cycles24_5()
        );

        // Regular sequence: 8 conversions of CH2 (V_in)
        self.adc.sqr1().write(|w| unsafe {
            w.l().set(7)
                .sq1().bits(2).sq2().bits(2)
                .sq3().bits(2).sq4().bits(2)
        });
        self.adc.sqr2().write(|w| unsafe {
            w.sq5().bits(2).sq6().bits(2)
                .sq7().bits(2).sq8().bits(2)
        });

        // Injected: 2x CH7 (I_B), triggered by TIM1_TRGO
        self.adc.jsqr().write(|w| unsafe {
            w.jl().set(1)
                .jextsel().tim1_trgo()
                .jexten().rising_edge()
                .jsq1().bits(7)
                .jsq2().bits(7)
        });

        // Regular trigger: TIM1_TRGO2
        self.adc.cfgr().modify(|_, w|
            w.ovrmod().set_bit()
                .extsel().tim1_trgo2()
                .exten().rising_edge()
        );
    }

    pub fn start(&self) {
        // Enable if not already enabled
        if self.adc.cr().read().aden().bit_is_clear() {
            self.adc.isr().modify(|_, w| w.adrdy().variant(ADRDYW::Clear));
            self.adc.cr().modify(|_, w| w.aden().set_bit());
            while self.adc.isr().read().adrdy().bit_is_clear() {}
        }
        self.adc.cr().modify(|_, w| {
            w.adstart().set_bit().jadstart().set_bit()
        });
    }

    pub fn dr_addr(&self) -> u32 {
        self.adc.dr().as_ptr() as u32
    }


}