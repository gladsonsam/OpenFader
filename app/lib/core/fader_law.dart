// W2a mapping: fader laws (canonical implementation).
//
// UI dB readouts must use the registered provider law. Unknown providers
// have no inferred conversion.

import 'dart:math' as math;

const double topDb = 10;

/// Design and X-Air floor in dB (DL32S uses -120, carried on its own law).
const double floorDb = -90;

class FaderLaw {
  final String id;
  final String label;
  final double Function(double f) toDb;
  final double Function(double db) fromDb;
  final double floorDb;
  final double topDb;

  const FaderLaw({
    required this.id,
    required this.label,
    required this.toDb,
    required this.fromDb,
    required this.floorDb,
    required this.topDb,
  });
}

const List<List<double>> _designPoints = [
  [0, -90],
  [0.125, -50],
  [0.25, -30],
  [0.375, -20],
  [0.5, -10],
  [0.625, -5],
  [0.75, 0],
  [0.875, 5],
  [1, 10],
];

double _designToDb(double f) {
  if (!f.isFinite || f <= 0.003) return double.negativeInfinity;
  for (var i = 1; i < _designPoints.length; i++) {
    if (f <= _designPoints[i][0]) {
      final a = _designPoints[i - 1];
      final b = _designPoints[i];
      return a[1] + ((b[1] - a[1]) * (f - a[0])) / (b[0] - a[0]);
    }
  }
  return topDb;
}

double _designFromDb(double db) {
  if (!db.isFinite || db <= floorDb) return 0;
  for (var i = 1; i < _designPoints.length; i++) {
    if (db <= _designPoints[i][1]) {
      final a = _designPoints[i - 1];
      final b = _designPoints[i];
      return a[0] + ((b[0] - a[0]) * (db - a[1])) / (b[1] - a[1]);
    }
  }
  return 1;
}

/// X-Air / X32 "level" curve (joints 0.0625/-60 .. 1/+10).
double _xairToDb(double f) {
  if (!f.isFinite || f <= 0) return double.negativeInfinity;
  if (f >= 0.5) return 40 * f - 30;
  if (f >= 0.25) return 80 * f - 50;
  if (f >= 0.0625) return 160 * f - 70;
  return 480 * f - 90;
}

double _xairFromDb(double db) {
  if (!db.isFinite || db <= floorDb) return 0;
  if (db >= topDb) return 1;
  if (db >= -10) return 0.5 + (db + 10) / 40;
  if (db >= -30) return 0.25 + (db + 30) / 80;
  if (db >= -60) return 0.0625 + (db + 60) / 160;
  return (db - floorDb) / 480;
}

const List<List<double>> _dl32sPoints = [
  [0, -120],
  [1 / 9, -60],
  [2 / 9, -40],
  [3 / 9, -30],
  [4 / 9, -20],
  [5 / 9, -10],
  [6 / 9, -5],
  [7 / 9, 0],
  [8 / 9, 5],
  [1, 10],
];

double _dl32sToDb(double f) {
  if (!f.isFinite || f <= 0) return double.negativeInfinity;
  for (var i = 1; i < _dl32sPoints.length; i++) {
    if (f <= _dl32sPoints[i][0]) {
      final a = _dl32sPoints[i - 1];
      final b = _dl32sPoints[i];
      return a[1] + ((b[1] - a[1]) * (f - a[0])) / (b[0] - a[0]);
    }
  }
  return topDb;
}

double _dl32sFromDb(double db) {
  if (!db.isFinite || db <= -120) return 0;
  if (db >= topDb) return 1;
  for (var i = 1; i < _dl32sPoints.length; i++) {
    if (db <= _dl32sPoints[i][1]) {
      final a = _dl32sPoints[i - 1];
      final b = _dl32sPoints[i];
      return a[0] + ((b[0] - a[0]) * (db - a[1])) / (b[1] - a[1]);
    }
  }
  return 1;
}

/// Design fixture law (fixture mode only; never bound to the engine).
const FaderLaw designLaw = FaderLaw(
  id: 'design',
  label: 'Design fixture law',
  toDb: _designToDb,
  fromDb: _designFromDb,
  floorDb: floorDb,
  topDb: topDb,
);

/// X-Air law (the default engine law; X32 registers its own entry below
/// sharing this documented curve).
const FaderLaw xairLaw = FaderLaw(
  id: 'xair',
  label: 'X-Air / X32',
  toDb: _xairToDb,
  fromDb: _xairFromDb,
  floorDb: floorDb,
  topDb: topDb,
);

/// Behringer X32 law: the documented X-Air/X32 "level" curve
/// (protocol reference v4.09-02 appendix: joints 0.0625/-60 .. 1/+10), registered
/// explicitly so X32 never silently inherits another provider's law.
const FaderLaw x32Law = FaderLaw(
  id: 'x32',
  label: 'Behringer X32',
  toDb: _xairToDb,
  fromDb: _xairFromDb,
  floorDb: floorDb,
  topDb: topDb,
);

/// Mackie DL32S law (floor -120 dB).
const FaderLaw dl32sLaw = FaderLaw(
  id: 'dl32s',
  label: 'Mackie DL32S',
  toDb: _dl32sToDb,
  fromDb: _dl32sFromDb,
  floorDb: -120,
  topDb: topDb,
);

// OpenFader WING protocol normalization is linear over the full dB range.
// The provider sends engineering dB, never WING's normalized reply argument.
double _wingToDb(double f) => !f.isFinite || f <= 0
    ? double.negativeInfinity
    : -144 + f.clamp(0, 1) * 154;
double _wingFromDb(double db) =>
    !db.isFinite || db <= -144 ? 0 : ((db + 144) / 154).clamp(0, 1).toDouble();

const FaderLaw wingLaw = FaderLaw(
  id: 'wing',
  label: 'Behringer WING',
  toDb: _wingToDb,
  fromDb: _wingFromDb,
  floorDb: -144,
  topDb: 10,
);

// Soundcraft Ui: a smooth curve instead of joints. 0 dB is at 0.7647.
double _soundcraftUiToDb(double f) {
  if (!f.isFinite || f <= 0) return double.negativeInfinity;
  final v = f.clamp(0.0, 1.0);
  final amp = 2.676529517952372e-4 *
      math.exp(v *
          (23.90844819639692 +
              v *
                  (-26.23877598214595 +
                      (12.195249692570245 - 0.4878099877028098 * v) * v))) *
      (v < 0.055 ? math.sin(28.559933214452666 * v) : 1.0);
  if (amp <= 0) return double.negativeInfinity;
  return 20 * math.log(amp) / math.ln10;
}

double _soundcraftUiFromDb(double db) {
  if (!db.isFinite || db <= -120) return 0;
  if (db >= topDb) return 1;
  var low = 0.0;
  var high = 1.0;
  for (var i = 0; i < 60; i++) {
    final mid = (low + high) / 2;
    if (_soundcraftUiToDb(mid) < db) {
      low = mid;
    } else {
      high = mid;
    }
  }
  return (low + high) / 2;
}

const FaderLaw soundcraftUiLaw = FaderLaw(
  id: 'soundcraft-ui',
  label: 'Soundcraft Ui',
  toDb: _soundcraftUiToDb,
  fromDb: _soundcraftUiFromDb,
  floorDb: -120,
  topDb: topDb,
);

// Allen & Heath Qu: straight lines between the protocol's dB points.
// Raw value 01 is -60 dB; raw 00 is off.
const List<int> _quRaw = [
  1,
  12,
  16,
  23,
  31,
  39,
  47,
  54,
  63,
  79,
  98,
  114,
  127,
];
const List<double> _quDb = [
  -60,
  -45,
  -40,
  -35,
  -30,
  -25,
  -20,
  -15,
  -10,
  -5,
  0,
  5,
  10,
];

double _quToDb(double f) {
  if (!f.isFinite || f <= 0) return double.negativeInfinity;
  final va = f.clamp(0.0, 1.0) * 127;
  if (va <= 1) return -60;
  for (var i = 1; i < _quRaw.length; i++) {
    if (va <= _quRaw[i]) {
      final a = _quRaw[i - 1];
      final b = _quRaw[i];
      return _quDb[i - 1] +
          ((_quDb[i] - _quDb[i - 1]) * (va - a)) / (b - a);
    }
  }
  return topDb;
}

double _quFromDb(double db) {
  if (db.isNaN || db < _quDb.first) return 0;
  if (db >= topDb) return 1;
  for (var i = 1; i < _quDb.length; i++) {
    if (db <= _quDb[i]) {
      final va = _quRaw[i - 1] +
          ((_quRaw[i] - _quRaw[i - 1]) * (db - _quDb[i - 1])) /
              (_quDb[i] - _quDb[i - 1]);
      return va / 127;
    }
  }
  return 1;
}

const FaderLaw quLaw = FaderLaw(
  id: 'qu',
  label: 'Allen & Heath Qu',
  toDb: _quToDb,
  fromDb: _quFromDb,
  // Off, one step below the lowest level.
  floorDb: -61,
  topDb: topDb,
);

// Yamaha: straight lines between the documented position and dB
// points. Position 0 is off; everything below 0.01 is -138 dB.
const List<List<double>> _yamahaPoints = [
  [0.01, -138],
  [0.05, -80],
  [0.10, -60],
  [0.20, -40],
  [0.30, -30],
  [0.42, -20],
  [0.50, -15],
  [0.60, -10],
  [0.70, -5],
  [0.80, 0],
  [0.90, 5],
  [1, 10],
];

double _yamahaToDb(double f) {
  if (!f.isFinite || f <= 0) return double.negativeInfinity;
  final p = f.clamp(0.0, 1.0);
  if (p < _yamahaPoints.first[0]) return _yamahaPoints.first[1];
  for (var i = 1; i < _yamahaPoints.length; i++) {
    if (p <= _yamahaPoints[i][0]) {
      final a = _yamahaPoints[i - 1];
      final b = _yamahaPoints[i];
      return a[1] + ((b[1] - a[1]) * (p - a[0])) / (b[0] - a[0]);
    }
  }
  return topDb;
}

double _yamahaFromDb(double db) {
  if (!db.isFinite || db < _yamahaPoints.first[1]) return 0;
  if (db >= topDb) return 1;
  for (var i = 1; i < _yamahaPoints.length; i++) {
    if (db <= _yamahaPoints[i][1]) {
      final a = _yamahaPoints[i - 1];
      final b = _yamahaPoints[i];
      return a[0] + ((b[0] - a[0]) * (db - a[1])) / (b[1] - a[1]);
    }
  }
  return 1;
}

const FaderLaw yamahaLaw = FaderLaw(
  id: 'yamaha',
  label: 'Yamaha',
  toDb: _yamahaToDb,
  fromDb: _yamahaFromDb,
  floorDb: -139,
  topDb: topDb,
);

// PreSonus StudioLive Series III: 0 is off, a 57.98 log curve below unity
// at 0.7335908 (not below -84 dB), and a straight line to +10 dB above it.
double _studioliveToDb(double f) {
  if (!f.isFinite || f <= 0) return double.negativeInfinity;
  const unity = 0.7335908;
  final p = f.clamp(0.0, 1.0);
  if (p < unity) {
    final db = 57.98 * math.log(p / unity) / math.ln10;
    return db < -84 ? -84 : db;
  }
  return topDb * (p - unity) / (1 - unity);
}

double _studioliveFromDb(double db) {
  if (!db.isFinite || db <= -84) return 0;
  if (db >= topDb) return 1;
  const unity = 0.7335908;
  if (db < 0) {
    return unity * math.pow(10, db / 57.98).toDouble();
  }
  return unity + (db / topDb) * (1 - unity);
}

const FaderLaw studioliveLaw = FaderLaw(
  id: 'studiolive',
  label: 'PreSonus StudioLive',
  toDb: _studioliveToDb,
  fromDb: _studioliveFromDb,
  floorDb: -84,
  topDb: topDb,
);

// Allen & Heath SQ: the same position points as the Yamaha law, with the
// SQ floor.
const FaderLaw sqLaw = FaderLaw(
  id: 'sq',
  label: 'Allen & Heath SQ',
  toDb: _yamahaToDb,
  fromDb: _yamahaFromDb,
  floorDb: -89,
  topDb: topDb,
);

// Allen & Heath dLive: steps of half a dB, off at the bottom.
double _dliveToDb(double f) {
  if (!f.isFinite || f <= 0) return double.negativeInfinity;
  return f.clamp(0.0, 1.0) * 63.5 - 53.5;
}

double _dliveFromDb(double db) {
  if (!db.isFinite) return db > 0 ? 1 : 0;
  return ((db + 53.5) / 63.5).clamp(0.0, 1.0);
}

const FaderLaw dliveLaw = FaderLaw(
  id: 'dlive',
  label: 'Allen & Heath dLive',
  toDb: _dliveToDb,
  fromDb: _dliveFromDb,
  floorDb: -53.5,
  topDb: topDb,
);

const Map<String, FaderLaw> _laws = {
  'wing': wingLaw,
  'design': designLaw,
  'xair': xairLaw,
  'x32': x32Law,
  'dl32s': dl32sLaw,
  'soundcraft-ui': soundcraftUiLaw,
  'qu': quLaw,
  'yamaha': yamahaLaw,
  'studiolive': studioliveLaw,
  'sq': sqLaw,
  'dlive': dliveLaw,
};

/// Registered provider law, or null when no conversion is known.
FaderLaw? lawForDriver(String? driver) => _laws[driver];

