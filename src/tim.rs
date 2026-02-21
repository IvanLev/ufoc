#![allow(unsafe_code)]
#![allow(dead_code)]

use stm32g4xx_hal::{
    stm32::TIM1,
    rcc::Rcc,
};

pub struct BldcPwm {
    tim: TIM1,
}

impl BldcPwm {
    /// Configure TIM1 for 3-phase complementary center-aligned PWM.
    ///
    /// `period` is in timer ticks. At 170 MHz with no prescaler,
    /// 1 tick = ~5.9 ns. For center-aligned mode the actual PWM
    /// frequency is `f_clk / (2 * period)`.
    pub fn new(tim: TIM1, period: u32, rcc: &mut Rcc) -> Self {
        rcc.apb2enr().modify(|_, w| w.tim1en().set_bit());

        let pwm = BldcPwm { tim };
        pwm.configure(period);
        pwm
    }

    fn configure(&self, period: u32) {
        let tim = &self.tim;

        // ---- Disable timer ----
        tim.cr1().modify(|_, w| w.cen().clear_bit());

        // ---- CR1: center-aligned mode 1 (CMS = 01) ----
        tim.cr1().write(|w| w.cms().set(0b01).arpe().set_bit());

        // ---- CR2: MMS = 111 (OC4REF), MMS2 = 1000 (OC5REF) ----
        tim.cr2().write(|w| unsafe {
            w.mms().bits(0b111)
                .mms2().bits(0b1000)
        });

        // ---- No prescaler ----
        tim.psc().write(|w| w.psc().set(0));

        // ---- ARR: period ----
        tim.arr().write(|w| w.arr().set(period - 1));

        // ---- RCR: update event every full PWM cycle ----
        // In center-aligned mode the counter counts up then down,
        // RCR=1 means UEV fires every 2 half-periods = 1 full period.
        tim.rcr().write(|w| w.rep().set(1));

        // ---- CCMR1: CH1 and CH2 → PWM mode 1, preload enabled ----
        tim.ccmr1_output().write(|w| w.oc1m().set(0b110).oc1pe().set_bit()
            .oc2m().set(0b110).oc2pe().set_bit());

        // ---- CCMR2: CH3 → PWM mode 1, preload; CH4 → PWM mode 1 ----
        tim.ccmr2_output().write(|w| w.oc3m().set(0b110).oc3pe().set_bit()
            .oc4m().set(0b110).oc4pe().set_bit());

        // ---- CCMR3: CH5 → PWM mode 1, preload ----
        // NOTE: ccmr3_output() is a PAC method on advanced timers
        tim.ccmr3_output().write(|w| w.oc5m().set(0b110).oc5pe().set_bit());

        // ---- CCER: enable CH1/2/3 and their complementary outputs ----
        tim.ccer().write(|w| {
            w.cc1e().set_bit().cc1ne().set_bit()
                .cc2e().set_bit().cc2ne().set_bit()
                .cc3e().set_bit().cc3ne().set_bit()
        });

        // ---- BDTR: dead time = 85 ticks (~500 ns @ 170 MHz), OSSI ----
        tim.bdtr().write(|w| w.dtg().set(85).ossi().set_bit());

        // ---- Initial CCR values ----
        tim.ccr1().write(|w| w.ccr().set(period / 4));
        tim.ccr2().write(|w| w.ccr().set(period / 2));
        tim.ccr3().write(|w| w.ccr().set(3 * (period / 4)));
        tim.ccr4().write(|w| w.ccr().set(period - 2));
        tim.ccr5().write(|w| w.ccr().set(1));

        // ---- UG: force update to latch all preloaded registers ----
        tim.egr().write(|w| w.ug().set_bit());

        // ---- Clear UIF, enable update and break interrupts ----
        tim.sr().modify(|_, w| w.uif().clear_bit());
        tim.dier().modify(|_, w| w.uie().set_bit().bie().set_bit());

        // ---- Start timer ----
        tim.cr1().modify(|_, w| w.cen().set_bit());
    }

    /// Enable the main output (MOE) — call after fault recovery or startup.
    pub fn enable_output(&self) {
        self.tim.bdtr().modify(|_, w| w.moe().set_bit());
    }

    /// Update the three PWM duty cycles.
    /// Values are u16 full-scale (0=0%, 65535=100%).
    pub fn set_duty(&self, ch1: u16, ch2: u16, ch3: u16) {
        let arr = self.tim.arr().read().arr().bits();
        self.tim.ccr1().write(|w| w.ccr().set((ch1 as u32) * arr / 65536));
        self.tim.ccr2().write(|w| w.ccr().set((ch2 as u32) * arr / 65536));
        self.tim.ccr3().write(|w| w.ccr().set((ch3 as u32) * arr / 65536));
    }

    /// Stop the timer and reset the counter.
    pub fn stop(&self) {
        self.tim.cr1().modify(|_, w| w.cen().clear_bit());
        self.tim.cnt().reset();
    }
}