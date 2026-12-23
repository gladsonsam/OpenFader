/// [value] one step on, within [min] and [max]. A step that would end just
/// before an end goes all the way: a mixer rounds what it stores, so the way
/// back is never exactly as long.
double stepped(double value, double by, {double min = 0, double max = 1}) {
  final next = value + by, near = by.abs() / 2;
  if (next - min < near) return min;
  if (max - next < near) return max;
  return next;
}
