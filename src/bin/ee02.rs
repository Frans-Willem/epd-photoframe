#![no_std]
#![no_main]
#![deny(
    clippy::mem_forget,
    reason = "mem::forget is generally not safe to do with esp_hal types, especially those \
    holding buffers for the duration of a data transfer."
)]

use embassy_executor::Spawner;
use esp_hal::clock::CpuClock;

use esp_hal::gpio::{Input, InputConfig, Pin, Pull};
use esp_hal::gpio::{Level, Output, OutputConfig};

use esp_hal::spi::Mode as SpiMode;
use esp_hal::spi::master::Config as SpiConfig;
use esp_hal::spi::master::Spi;
use esp_hal::uart::{Config as UartConfig, UartRx};

extern crate alloc;

use epd_photoframe::app::{AppHardware, init_runtime, run_app};
use epd_photoframe::panel::t133a01::T133A01;

// This creates a default app-descriptor required by the esp-idf bootloader.
// For more information see: <https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-reference/system/app_image_format.html#application-description>
esp_bootloader_esp_idf::esp_app_desc!();

// Seeed XIAO ePaper Display Board EE02 (XIAO ESP32-S3 Plus) driving the
// 13.3" T133A01 panel. Pins from the EE02 V1.0 schematic and Seeed_GFX2's
// `Config_XIAO_ePaper_EE02_Board`; button roles from Seeed's EE02 hardware
// overview (KEY1 previous, KEY2 next, KEY3 refresh).
//
// Unlike the E10xx boards, the EE02's USB-C goes straight to the ESP32-S3's
// native USB on GPIO19/GPIO20, so those pins must stay untouched, and
// GPIO43/GPIO44 (UART0 on the E10xx) carry the panel power enable and
// master chip select. The board has no SHT40, charger IC, or buzzer.

#[esp_rtos::main]
async fn main(spawner: Spawner) -> ! {
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::max());
    let peripherals = esp_hal::init(config);

    init_runtime(
        peripherals.PSRAM,
        peripherals.TIMG0,
        peripherals.SW_INTERRUPT,
    );

    let (gpio_btn_refresh, gpio_btn_previous, gpio_btn_next, led_pin) = (
        // KEY3 / KEY1 / KEY2 on the silkscreen.
        peripherals.GPIO5,
        peripherals.GPIO2,
        peripherals.GPIO3,
        // XIAO user LED.
        peripherals.GPIO21,
    );

    let (refresh_button_label, has_sy6974b) = ("Refresh button", false);
    // GPIO44 is the panel's master CS here, so park the test-mode UART RX
    // on GPIO46, which the XIAO module leaves unconnected.
    let uart_rx = UartRx::new(peripherals.UART0, UartConfig::default())
        .unwrap()
        .with_rx(peripherals.GPIO46)
        .into_async();

    // --- Build the panel SPI bus and EPD driver (shared by both flows) ---
    let epd_spi_bus = Spi::new(
        peripherals.SPI2,
        SpiConfig::default()
            .with_write_bit_order(esp_hal::spi::BitOrder::MsbFirst)
            .with_frequency(esp_hal::time::Rate::from_mhz(20))
            .with_mode(SpiMode::_0),
    )
    .unwrap();

    let mut epd_spi_bus = epd_spi_bus
        .with_sck(peripherals.GPIO7)
        .with_miso(peripherals.GPIO8)
        .with_mosi(peripherals.GPIO9)
        .into_async();

    let epd = T133A01::new(
        &mut epd_spi_bus,
        // SPIO_CS_M / SPIO_CS_S.
        Output::new(peripherals.GPIO44, Level::Low, OutputConfig::default()),
        Output::new(peripherals.GPIO41, Level::Low, OutputConfig::default()),
        Input::new(
            peripherals.GPIO4,
            InputConfig::default().with_pull(Pull::Up),
        ),
        Output::new(peripherals.GPIO10, Level::Low, OutputConfig::default()),
        Output::new(peripherals.GPIO38, Level::Low, OutputConfig::default()),
        // GPIO43: PWR_EN, switches the panel's VCC_3V3 rail; high while powered.
        Output::new(peripherals.GPIO43, Level::Low, OutputConfig::default()),
    );

    // Nothing lives on I²C here (`has_sht40: false`), but the app still
    // takes a bus; put it on GPIO47/GPIO48, which the XIAO leaves
    // unconnected, so GPIO19/GPIO20 stay with USB.
    let i2c0 =
        esp_hal::i2c::master::I2c::new(peripherals.I2C0, esp_hal::i2c::master::Config::default())
            .unwrap()
            .with_sda(peripherals.GPIO47)
            .with_scl(peripherals.GPIO48)
            .into_async();

    let board = AppHardware {
        gpio_btn_refresh: gpio_btn_refresh.degrade(),
        gpio_btn_previous: gpio_btn_previous.degrade(),
        gpio_btn_next: gpio_btn_next.degrade(),
        led_pin: led_pin.degrade(),
        refresh_button_label,
        has_sy6974b,
        has_sht40: false,
        uart_rx,
        spi_bus: epd_spi_bus,
        epd,
        i2c0,
        flash: peripherals.FLASH,
        lpwr: peripherals.LPWR,
        wifi: peripherals.WIFI,
        // ADC_EN: switches VBAT onto the /2 divider feeding GPIO1.
        battery_enable_pin: peripherals.GPIO6.degrade(),
        adc1: peripherals.ADC1,
        battery_sense: peripherals.GPIO1,
        ledc: peripherals.LEDC,
        // No buzzer on the EE02; GPIO45 is unconnected on the XIAO.
        buzzer_pin: peripherals.GPIO45,
    };

    run_app(spawner, board).await
}
