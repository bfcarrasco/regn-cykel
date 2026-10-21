// Alle indstillinger kommer fra miljøvariabler (sættes i xCloud .env).
const env = process.env;
const num = (v: string | undefined, d: number) => (v !== undefined && v !== '' && !Number.isNaN(Number(v)) ? Number(v) : d);

export interface Place {
  name: string;
  lat: number;
  lon: number;
}

export const CFG = {
  port: num(env.PORT, 3000),
  speedKmh: num(env.SPEED_KMH, 18),
  work: { name: env.WORK_NAME || 'Innovation Living', lat: num(env.WORK_LAT, 56.486993), lon: num(env.WORK_LON, 10.055539) } as Place,
  // Standard er Randers centrum. Den rigtige adresse sættes kun i .env på serveren.
  home: { name: env.HOME_NAME || 'Hjem', lat: num(env.HOME_LAT, 56.4607), lon: num(env.HOME_LON, 10.0364) } as Place,
  userAgent: 'regn-cykel/2.0 (github.com/SolidDigitalDK/regn-cykel)',
};

// Tærskler (mm/t)
export const RAIN = {
  show: 0.15, // vises på kortet
  wet: 0.5, // tæller som "regn"
};

export const PLAN = {
  horizonMin: 180, // planlæg 3 timer frem
  stepMin: 5,
};

export const RADAR = {
  frames: 13, // 1 time historik (5-min interval)
  halfSizePx: 240, // crop: 480 x 480 px a 500 m = 240 x 240 km
  maxLeadMin: 120, // nowcast-horisont
  outPx: 480, // størrelse på PNG-lag
};
