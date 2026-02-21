use stm32g4xx_hal::{
    gpio::{gpioa, gpiob, gpioc, Analog, Output, PushPull, GpioExt},
    pac,
    rcc::Rcc,
};

pub struct Pins {
    pub led: gpioc::PC6<Output<PushPull>>,
    // ADC pins held here to prevent them being reconfigured
    pub v_in: gpioa::PA0<Analog>,
    pub i_a:  gpioa::PA1<Analog>,
    pub i_b:  gpioa::PA7<Analog>,
    pub i_c:  gpiob::PB0<Analog>,
    pub temp: gpiob::PB14<Analog>,
    pub pot: gpiob::PB12<Analog>,
}

pub fn setup(
    gpioa: pac::GPIOA,
    gpiob: pac::GPIOB,
    gpioc: pac::GPIOC,
    rcc: &mut Rcc,
) -> Pins {
    let gpioa = gpioa.split(rcc);
    let gpiob = gpiob.split(rcc);
    let gpioc = gpioc.split(rcc);

    // TIM1 PWM outputs — high side (AF6)
    let _ = gpioa.pa8.into_alternate::<6>();
    let _ = gpioa.pa9.into_alternate::<6>();
    let _ = gpioa.pa10.into_alternate::<6>();

    // TIM1 PWM outputs — low side (AF6/AF4)
    //For uFOC?
    //let _ = gpiob.pb13.into_alternate::<6>();
    //let _ = gpiob.pb14.into_alternate::<6>();

    //For G431-ESC
    let _ = gpioc.pc13.into_alternate::<4>();
    let _ = gpioa.pa12.into_alternate::<6>();

    let _ = gpiob.pb15.into_alternate::<4>();

    Pins {
        led:  gpioc.pc6.into_push_pull_output(),
        v_in: gpioa.pa0.into_analog(),
        i_a:  gpioa.pa1.into_analog(),
        i_b:  gpioa.pa7.into_analog(),
        i_c:  gpiob.pb0.into_analog(),
        temp: gpiob.pb14.into_analog(),
        pot: gpiob.pb12.into_analog(),
    }
}