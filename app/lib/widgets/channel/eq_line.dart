import 'dart:ui';

/// The line of an EQ response across [width]. A flat stretch is one segment:
/// drawn as many, some of it comes out thicker than the rest.
Path eqLine(List<double> db, double width, double Function(double db) yOf) {
  final path = Path();
  bool same(int a, int b) => (db[a] - db[b]).abs() < .001;
  for (var i = 0; i < db.length; i++) {
    final x = width * i / (db.length - 1);
    if (i == 0) {
      path.moveTo(x, yOf(db[i]));
    } else if (i == db.length - 1 || !same(i, i - 1) || !same(i, i + 1)) {
      path.lineTo(x, yOf(db[i]));
    }
  }
  return path;
}

bool eqIsFlat(List<double> db) => db.every((value) => value.abs() < .001);
