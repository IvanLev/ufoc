#![warn(unsafe_code)]
#![no_std]
#![no_main]

mod tim;
mod gpio;
mod adc;
mod dma;
mod foc;

use defmt_rtt as _; // global logger
use panic_probe as _;

#[defmt::panic_handler]
fn panic() -> ! {
    cortex_m::asm::udf()
}

use stm32g4xx_hal as hal;
use hal::{
    pwr::PwrExt,
    prelude::*,
};

defmt::timestamp!("{=u32:us}", {
    unsafe { (*stm32g4xx_hal::stm32::TIM2::ptr()).cnt().read().bits() }
});

#[rtic::app(device = stm32g4xx_hal::stm32g4::stm32g431, peripherals = true, dispatchers = [EXTI0])]
mod app {
    use crate::dma::Dma;
use super::*;
    use defmt::info;
    use stm32g4xx_hal::rcc;
    use crate::adc::{Adc1, Adc2};
    use crate::dma::MonitorData;
    use crate::tim::BldcPwm;
    use crate::gpio::Pins;
    use core::sync::atomic::Ordering;
    use crate::dma::NEW_DATA;
    use crate::foc::{clarke, park, inv_park, svpwm};

    #[shared]
    struct Shared {
        monitor: Option<MonitorData>,
    }

    #[local]
    struct Local {
        delay: hal::delay::SystDelay,
        pins: Pins,
        pwm: BldcPwm,
        dma: Dma,
        adc1: Adc1,
        adc2: Adc2,
    }

    #[init]
    fn init(cx: init::Context) -> (Shared, Local) {
        info!("init");

        let dp = cx.device;
        let mut cp = cx.core;

        #[allow(unsafe_code)]
        unsafe {
            let rcc = &*stm32g4xx_hal::stm32::RCC::ptr();
            rcc.ahb2enr().modify(|_, w| w.adc12en().set_bit());
            rcc.ccipr().modify(|_, w| w.adc12sel().pllp()); // 0b10 = PLLP
            rcc.ahb1enr().modify(|_, w| {
                w.dma1en().set_bit()
                    .dma2en().set_bit()
                    .dmamux1en().set_bit()
            });
        }
        let rcc_config = rcc::Config::new(rcc::SysClockSrc::PLL)
            .pll_cfg(rcc::PllConfig {
                mux: rcc::PllSrc::HSI,
                m: rcc::PllMDiv::DIV_4,
                n: rcc::PllNMul::MUL_85,
                r: Some(rcc::PllRDiv::DIV_2),
                q: None,
                p: Some(rcc::PllPDiv::DIV_8),
            })
            .boost(true)
            .ahb_psc(rcc::Prescaler::NotDivided)
            .apb1_psc(rcc::Prescaler::NotDivided)
            .apb2_psc(rcc::Prescaler::NotDivided);

        let pwr = dp.PWR.constrain()
            .vos(stm32g4xx_hal::pwr::VoltageScale::Range1 { enable_boost: true })
            .freeze();
        let rcc = dp.RCC.constrain();
        let mut rcc = rcc.freeze(rcc_config, pwr);

        unsafe {
            let rcc = &*stm32g4xx_hal::stm32::RCC::ptr();
            rcc.apb1enr1().modify(|_, w| w.tim2en().set_bit());

            let tim2 = &*stm32g4xx_hal::stm32::TIM2::ptr();
            tim2.psc().write(|w| w.psc().bits(169));
            tim2.arr().write(|w| w.bits(u32::MAX));
            // Add this to latch the prescaler:
            tim2.egr().write(|w| w.ug().set_bit());
            tim2.cr1().modify(|_, w| w.cen().set_bit());
        }

        cp.SCB.enable_icache();
        cp.SCB.enable_dcache(&mut cp.CPUID);

        let pins = gpio::setup(dp.GPIOA, dp.GPIOB, dp.GPIOC, &mut rcc);
        info!("gpio setup done");

        info!("before adc12common modify");
        // ADC1 CR reset value is 0x2000_0000 (DEEPPWD=1), we cleared it
        let adc1_cr = unsafe { (*stm32g4xx_hal::stm32::ADC1::ptr()).cr().read().bits() };
        defmt::info!("ADC1 CR: {:#010x} (expect != 0x2000_0000)", adc1_cr);

        let common = dp.ADC12_COMMON;
        common.ccr().modify(|_, w| w.dual().dual_rj());
        let mut adc1 = Adc1::new(dp.ADC1);
        let adc2 = Adc2::new(dp.ADC2);

        adc1.setup(&common);
        adc2.setup();
        info!("adc setup done");

        let dma = Dma::new(
            dp.DMA1,
            &dp.DMAMUX,
            adc1.dr_addr(),
            adc2.dr_addr(),
        );

        let pwm = BldcPwm::new(dp.TIM1, 8500, &mut rcc);
        pwm.enable_output();

        adc1.start();
        adc2.start();

        // Delay from SYST
        let delay = cp.SYST.delay(&rcc.clocks);

        info!("init complete");

        (
            Shared { monitor: None },
            Local {dma, adc1, adc2, delay, pins, pwm },
        )
    }

    /// FOC interrupt — triggered by ADC1 injected end of sequence
    #[task(binds = ADC1_2, local = [adc1, adc2, pwm, pins, count: u32 = 0])]
    fn foc_loop(cx: foc_loop::Context) {
        cx.local.adc1.clear_jeos();

        let i_a = cx.local.adc1.jdr1();
        let i_b = cx.local.adc2.jdr1();
        let i_c = -(i_a + i_b);

        // Clarke and Park with theta=0 for now
        let (i_alpha, i_beta) = clarke(i_a, i_b, i_c);
        let (i_d, i_q) = park(i_alpha, i_beta, 0.0);

        // Zero voltage output for now
        let (v_alpha, v_beta) = inv_park(0.0, 0.0, 0.0);
        let (duty_a, duty_b, duty_c) = svpwm(v_alpha, v_beta);

        cx.local.pwm.set_duty(duty_a, duty_b, duty_c);

        *cx.local.count += 1;
        if *cx.local.count >= 10_000 {
            *cx.local.count = 0;
            cx.local.pins.led.toggle();
            defmt::info!("i_d={} i_q={}", i_d, i_q);
        }
    }

    /// DMA monitoring interrupt
    #[allow(unsafe_code)]
    #[task(binds = DMA1_CH1)]
    fn dma_complete(_cx: dma_complete::Context) {
        unsafe {
            (*stm32g4xx_hal::stm32::DMA1::ptr())
                .ifcr()
                .write(|w| w.ctcif1().set_bit());
        }
        NEW_DATA.store(true, Ordering::Release);
    }

    /// Idle — read monitor data and log
    #[idle(local = [dma])]
    fn idle(cx: idle::Context) -> ! {
        let dma = cx.local.dma;
        loop {
            if let Some(data) = dma.read_monitor() {
                //defmt::info!("temp={} vbus={}mv", data.temperature_c, data.vbus_mv);
            }
            cortex_m::asm::wfi();
        }
    }
}