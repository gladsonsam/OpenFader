import 'destination_controls.dart';

/// How the travel of a fader or a knob maps to the values of a setting.
class ControlLaw {
  /// Rising positions from 0 to 1, with straight lines between them.
  final List<(double, double)> _points;
  const ControlLaw._(this._points);

  factory ControlLaw.even(double min, double max) =>
      ControlLaw._([(0, min), (1, max)]);

  static ControlLaw? parse(Object? raw) {
    if (raw is! List || raw.length < 2) return null;
    final points = <(double, double)>[];
    for (final point in raw) {
      if (point case [final num position, final num value]
          when position.isFinite &&
              value.isFinite &&
              (points.isEmpty ||
                  (position > points.last.$1 && value >= points.last.$2))) {
        points.add((position.toDouble(), value.toDouble()));
      } else {
        return null;
      }
    }
    return ControlLaw._(List.unmodifiable(points));
  }

  double valueAt(double position) {
    var (fromPosition, fromValue) = _points.first;
    if (position <= fromPosition) return fromValue;
    for (final (toPosition, toValue) in _points.skip(1)) {
      if (position <= toPosition) {
        final part = (position - fromPosition) / (toPosition - fromPosition);
        return fromValue + part * (toValue - fromValue);
      }
      (fromPosition, fromValue) = (toPosition, toValue);
    }
    return fromValue;
  }

  double positionOf(double value) {
    var (fromPosition, fromValue) = _points.first;
    if (value <= fromValue) return fromPosition;
    for (final (toPosition, toValue) in _points.skip(1)) {
      if (value <= toValue) {
        final part = (value - fromValue) / (toValue - fromValue);
        return fromPosition + part * (toPosition - fromPosition);
      }
      (fromPosition, fromValue) = (toPosition, toValue);
    }
    return fromPosition;
  }
}

/// One monitor, talkback, oscillator or player. Its settings are live
/// controls, each with its range, its choices and the value that the mixer
/// reports.
class MonitorPart {
  final List<DestinationControlVm> controls;

  /// Talkback can stay on after the key is let go.
  final bool latch;
  final Map<String, ControlLaw> _laws;
  const MonitorPart._(this.controls, this.latch, this._laws);

  String get name => controls.first.destinationName;

  DestinationControlVm? control(String id) =>
      controls.where((control) => control.id == id).firstOrNull;

  /// Turns the talkback or the oscillator on. A part without it holds what
  /// the others share, or cannot be turned off.
  DestinationControlVm? get enable => control('enable');

  /// Where talkback goes, a switch for each.
  Iterable<DestinationControlVm> get destinations => controls.where(
    (control) => control.id.startsWith('to_') || _assigns(control),
  );

  static bool _assigns(DestinationControlVm control) =>
      control.id.startsWith('assign_');

  /// The name of a destination, without the word for sending to it.
  static String labelOf(DestinationControlVm control) => _assigns(control)
      ? control.label.replaceFirst('Assign ', '')
      : control.label;

  /// Null for a control without a range.
  ControlLaw? law(DestinationControlVm control) => control.numeric
      ? _laws[control.id] ?? ControlLaw.even(control.min!, control.max!)
      : null;
}

typedef _PartDescriptor = ({
  String target,
  String surface,
  bool latch,
  Map<String, ControlLaw> laws,
});

/// What the connected mixer has for a page with monitor, talkback, oscillator
/// and USB player. A list is empty when the mixer lacks that.
class MonitorPageCaps {
  final List<_PartDescriptor> _monitor, _talkback, _oscillator, _player;
  const MonitorPageCaps._(
    this._monitor,
    this._talkback,
    this._oscillator,
    this._player,
  );
  static const none = MonitorPageCaps._([], [], [], []);

  factory MonitorPageCaps.fromCaps(Object? raw) => raw is Map
      ? MonitorPageCaps._(
          _parse(raw['monitor']),
          _parse(raw['talkback']),
          _parse(raw['oscillator']),
          _parse(raw['player']),
        )
      : none;

  static List<_PartDescriptor> _parse(Object? raw) => [
    if (raw is List)
      for (final part in raw)
        if (part case {
          'target': final String target,
          'surface': final String surface,
        })
          (
            target: target,
            surface: surface,
            latch: part['latch'] == true,
            laws: _parseLaws(part['laws']),
          ),
  ];

  static Map<String, ControlLaw> _parseLaws(Object? raw) {
    final laws = <String, ControlLaw>{};
    if (raw is! Map) return laws;
    for (final MapEntry(:key, :value) in raw.entries) {
      final law = ControlLaw.parse(value);
      if (key is String && law != null) laws[key] = law;
    }
    return laws;
  }

  /// Whether [control] is on the page.
  bool holds(DestinationControlVm control) =>
      [..._monitor, ..._talkback, ..._oscillator, ..._player].any(
        (part) =>
            part.target == control.target && part.surface == control.surface,
      );

  static List<MonitorPart> _resolve(
    List<_PartDescriptor> parts,
    List<DestinationControlVm> controls,
  ) {
    final found = <MonitorPart>[];
    for (final part in parts) {
      final own = [
        for (final control in controls)
          if (control.target == part.target && control.surface == part.surface)
            control,
      ];
      if (own.isNotEmpty) found.add(MonitorPart._(own, part.latch, part.laws));
    }
    return found;
  }

  List<MonitorPart> monitor(List<DestinationControlVm> controls) =>
      _resolve(_monitor, controls);
  List<MonitorPart> talkback(List<DestinationControlVm> controls) =>
      _resolve(_talkback, controls);
  List<MonitorPart> oscillator(List<DestinationControlVm> controls) =>
      _resolve(_oscillator, controls);
  List<MonitorPart> player(List<DestinationControlVm> controls) =>
      _resolve(_player, controls);
}
