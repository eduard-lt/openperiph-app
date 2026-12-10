// Sample data from the dev machine (PLAN.md hardware table, modules/*/src).
// Shape mirrors crates/core: DeviceInfo + Battery + SettingDescriptor, plus the
// Phase 4 schema fields (section, unit, description, quick), plus Phase 5
// profiles ({ active, names }; every device with settings has at least
// "Default"). `writeOnly` lists settings the device can't report. Values are mock.

// Phase 5b: a lighting zone is a normal section of three rows (DESIGN.md › Lighting).
// The Colour row shows only while the effect uses it (Static, Breathing).
// `lighting` is the schema's lighting role (SettingDescriptor::lighting): with
// two or more zones the window shows one "Lighting" section (render.js).
function lightingZone(key, section, effect, color, brightness) {
  return [
    { id: `${key}_effect`, label: 'Effect', section, lighting: 'effect', kind: { Choice: ['Off', 'Static', 'Breathing', 'Spectrum'] }, value: effect },
    { id: `${key}_color`, label: 'Colour', section, lighting: 'color', kind: { Color: {} }, value: color, shownWhen: { setting: `${key}_effect`, values: ['Static', 'Breathing'] } },
    { id: `${key}_brightness`, label: 'Brightness', section, lighting: 'brightness', kind: { Range: { min: 0, max: 100, step: 1 } }, value: brightness, unit: '%' },
  ];
}

// Rows whose shownWhen condition holds (the UI's model::shown).
function shownSettings(settings) {
  return settings.filter((s) => !s.shownWhen
    || s.shownWhen.values.includes(settings.find((o) => o.id === s.shownWhen.setting)?.value));
}

const DEVICES = [
  {
    id: 'steelseries:1038:22a1', slug: 'nova7', name: 'Arctis Nova 7', maker: 'SteelSeries', kind: 'Headset',
    icon: 'headphones', module: 'steelseries', usb: '1038:22a1', battery: { percent: 14, charging: false },
    writeOnly: ['auto_off'], profiles: { active: 'Default', names: ['Default', 'Music'] },
    settings: [
      { id: 'sidetone', label: 'Sidetone', section: 'Audio', kind: { Choice: ['Off', 'Low', 'Medium', 'High'] },
        value: 'Low', description: 'How much of your own voice you hear', quick: true },
      { id: 'mic_volume', label: 'Microphone volume', section: 'Audio', kind: { Range: { min: 0, max: 100, step: 1 } }, unit: '%', value: 71 },
      { id: 'auto_off', label: 'Turn off when idle', section: 'Power',
        kind: { Choice: ['Never', '1 min', '5 min', '10 min', '15 min', '30 min', '60 min'] }, value: '30 min' },
    ],
  },
  {
    id: 'razer:1532:00ab', slug: 'basilisk', name: 'Basilisk V3 Pro', maker: 'Razer', kind: 'Mouse',
    icon: 'mouse', module: 'razer', usb: '1532:00ab', battery: { percent: 71, charging: true },
    profiles: { active: 'Game', names: ['Default', 'Work', 'Game'] },
    settings: [
      { id: 'dpi', label: 'DPI', section: 'Sensor', kind: { Range: { min: 100, max: 30000, step: 50 } }, value: 1600,
        unit: 'DPI', description: 'Pointer speed of the sensor' },
      { id: 'dpi_stages', label: 'DPI stages', section: 'Sensor', kind: { Choice: ['1', '2', '3', '4', '5'] }, value: '3',
        description: 'The DPI button steps through these' },
      ...[400, 800, 1600, 3200, 6400].map((dpi, i) => ({
        id: `dpi_stage_${i + 1}`, label: `Stage ${i + 1}`, section: 'Sensor', kind: { Range: { min: 100, max: 30000, step: 50 } },
        value: dpi, unit: 'DPI',
        ...(i > 0 ? { shownWhen: { setting: 'dpi_stages', values: ['1', '2', '3', '4', '5'].slice(i) } } : {}),
      })),
      { id: 'dpi_stage', label: 'Current stage', section: 'Sensor', kind: { Choice: ['1', '2', '3', '4', '5'] }, value: '3',
        description: 'Sets DPI to that stage, like pressing the DPI button' },
      { id: 'polling_rate', label: 'Polling rate', section: 'Sensor', kind: { Choice: ['125 Hz', '500 Hz', '1000 Hz'] },
        value: '1000 Hz', description: 'Higher is smoother and uses more battery' },
      ...lightingZone('logo', 'Logo lighting', 'Static', '#00FF6A', 80),
      ...lightingZone('scroll_wheel', 'Scroll wheel lighting', 'Breathing', '#00FF6A', 80),
      ...lightingZone('underglow', 'Underglow lighting', 'Spectrum', '#2D6BFF', 40),
    ],
  },
  {
    id: 'logitech-hidpp:046d:c08b:ff', slug: 'g502', name: 'G502 HERO', maker: 'Logitech', kind: 'Mouse',
    icon: 'mouse', module: 'logitech-hidpp', usb: '046d:c08b', battery: null, connection: 'Wired',
    busyBy: 'Logitech G HUB', profiles: { active: 'Default', names: ['Default'] },
    settings: [
      { id: 'dpi', label: 'DPI', section: 'Sensor', kind: { Range: { min: 100, max: 25600, step: 50 } }, value: 2400,
        unit: 'DPI', description: 'Pointer speed of the sensor' },
      // No brightness control on this mouse: effect and colour only.
      ...lightingZone('main', 'Main lighting', 'Breathing', '#00DCFF', null).slice(0, 2),
      ...lightingZone('logo', 'Logo lighting', 'Breathing', '#00DCFF', null).slice(0, 2),
    ],
  },
  {
    id: 'logitech-hidpp:046d:c333:ff', slug: 'g610', name: 'G610 Orion', maker: 'Logitech', kind: 'Keyboard',
    icon: 'keyboard', module: 'logitech-hidpp', usb: '046d:c333', battery: null, connection: 'Wired',
    // White-only and can't report its lighting: brightness instead of colour, "last set".
    writeOnly: ['backlight_effect', 'backlight_brightness', 'logo_effect', 'logo_brightness'],
    profiles: { active: 'Default', names: ['Default'] },
    settings: [
      ...[lightingZone('backlight', 'Backlight', 'Static', null, 60), lightingZone('logo', 'Logo lighting', 'Breathing', null, 100)]
        .flatMap((z) => [z[0], z[2]])
        .map((s) => s.kind.Choice ? { ...s, kind: { Choice: ['Off', 'Static', 'Breathing'] } } : s),
    ],
  },
  {
    id: 'via:320f:5055', slug: 'qk75', name: 'QwertyKey75', maker: 'RDR', kind: 'Keyboard',
    icon: 'keyboard', module: 'via', usb: '320f:5055', battery: null, connection: 'Wired',
    settings: [
      { id: 'protocol', label: 'VIA protocol', section: 'Keyboard', kind: 'Info', value: '11' },
      { id: 'layers', label: 'Keymap layers', section: 'Keyboard', kind: 'Info', value: '4' },
    ],
  },
  {
    id: 'ddc:monitor-1', slug: 'mon1', name: 'Monitor 1', maker: 'DDC/CI', kind: 'Monitor',
    icon: 'monitor', module: 'ddc', usb: null, battery: null, connection: 'DisplayPort',
    profiles: { active: 'Day', names: ['Day', 'Evening'] },
    settings: [
      { id: 'brightness', label: 'Brightness', section: 'Display', kind: { Range: { min: 0, max: 100, step: 1 } }, value: 70, unit: '%', quick: true },
      { id: 'contrast', label: 'Contrast', section: 'Display', kind: { Range: { min: 0, max: 100, step: 1 } }, value: 75, unit: '%' },
    ],
  },
  {
    id: 'ddc:monitor-2', slug: 'mon2', name: 'Monitor 2', maker: 'DDC/CI', kind: 'Monitor',
    icon: 'monitor', module: 'ddc', usb: null, battery: null, connection: 'HDMI',
    profiles: { active: 'Default', names: ['Default'] },
    settings: [
      { id: 'brightness', label: 'Brightness', section: 'Display', kind: { Range: { min: 0, max: 100, step: 1 } }, value: 55, unit: '%', quick: true },
      { id: 'contrast', label: 'Contrast', section: 'Display', kind: { Range: { min: 0, max: 100, step: 1 } }, value: 75, unit: '%' },
    ],
  },
];

const UNKNOWN = [
  { slug: 'mystic', name: 'MYSTIC LIGHT', maker: 'MSI', usb: '1462:7d77', usagePage: '0xff00', interfaces: 1, icon: 'cpu' },
];

const MODULES = {
  installed: [
    { id: 'via', name: 'VIA keyboards', version: '0.1.0', tier: 'Built-in', perm: 'Keyboards with the VIA raw HID interface (page ff60)', devices: 1 },
    { id: 'ddc', name: 'Monitors (DDC/CI)', version: '0.1.0', tier: 'Built-in', perm: 'Monitors over DDC/CI, no USB access', devices: 2 },
    { id: 'hid-battery', name: 'Standard HID battery', version: '0.1.0', tier: 'Built-in', perm: 'Battery reports from any HID device, read only', devices: 0 },
    { id: 'steelseries', name: 'SteelSeries', version: '0.1.0', tier: 'Verified', perm: 'SteelSeries devices (1038), page ffc0', devices: 1 },
    { id: 'razer', name: 'Razer', version: '0.1.0', tier: 'Verified', perm: 'Razer devices (1532), interface 0', devices: 1, update: '0.2.0' },
    { id: 'logitech-hidpp', name: 'Logitech HID++', version: '0.1.0', tier: 'Verified', perm: 'Logitech devices (046d), pages ff00 and ff43', devices: 2 },
  ],
  available: [
    { id: 'msi-mystic-light', name: 'MSI Mystic Light', version: '0.1.0', tier: 'Community', perm: 'MSI devices (1462), page ff00', match: true },
    { id: 'corsair', name: 'Corsair', version: '0.1.0', tier: 'Community', perm: 'Corsair devices (1b1c)' },
  ],
};

// The sidebar's Lighting page (DESIGN.md › Lighting › One lighting for every
// device): the choice and who follows it, as config.toml keeps them.
const ALL_LIGHTING = { effect: 'Static', color: '#BF5AF2', follow: { basilisk: true, g502: true, g610: false, qk75: true } };
