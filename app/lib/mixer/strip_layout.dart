import 'dart:convert';

import 'package:flutter/foundation.dart' show listEquals;

/// Per-strip vertical composition. The strip renders [order] top-to-bottom,
/// skipping elements absent from [visible]. The meter has no row of its own:
/// it is fused into the fader cell and shown when the layout includes it.
///
/// Labels, descriptions and the row rules live on the element itself so the
/// strip, the settings editor and persisted layouts all use one typed model.
/// Adding an element means extending this enum; every consumer follows.
enum StripElement {
  source(label: 'Source', description: 'Input source', optional: true),
  processing(label: 'Processing', description: 'Gain, EQ and dynamics preview'),
  automix(
    label: 'Automix',
    description: 'Automix group, weight and gain',
    optional: true,
  ),
  sends(label: 'Sends', description: 'Levels to chosen mixes', optional: true),
  pan(label: 'Pan', description: 'Balance control'),
  groups(
    label: 'Groups',
    description: 'DCA, VCA and mute groups',
    optional: true,
  ),
  buttons(label: 'Button', description: 'Button you add', optional: true),
  mute(label: 'Mute', description: 'Mute button'),
  fader(label: 'Fader', description: 'Level control', mandatory: true),
  meter(
    label: 'Meter',
    description: 'Level meter inside the fader',
    fused: true,
  ),
  solo(label: 'Solo', description: 'Solo button'),
  nameplate(
    label: 'Nameplate',
    description: 'Channel number, icon and name',
    mandatory: true,
  );

  const StripElement({
    required this.label,
    required this.description,
    this.mandatory = false,
    this.fused = false,
    this.optional = false,
  });

  /// Short action/value name for editors and readouts.
  final String label;

  /// One line of context for the settings editor. The strip supplies context
  /// for the control itself, so this never becomes a strip label.
  final String description;

  /// Cannot be hidden: a strip without this element is unusable.
  final bool mandatory;

  /// Has no row of its own and is drawn inside its host element.
  final bool fused;

  /// Not on a strip before someone adds it.
  final bool optional;

  /// Whether [StripLayout.order] carries this element as a draggable row.
  bool get hasOwnRow => !fused;

  String get key => name;

  static StripElement? fromKey(Object? key) {
    for (final el in StripElement.values) {
      if (el.name == key) return el;
    }
    return null;
  }
}

enum StripPreview {
  gain('Gain'),
  eq('EQ'),
  gate('Gate'),
  comp('Compressor');

  final String label;
  const StripPreview(this.label);
}

/// Types of strip that can each have their own layout.
enum StripKind {
  input('Inputs'),
  bus('Buses'),
  main('Main');

  final String label;
  const StripKind(this.label);
}

Map<String, Object?> stripsToJson(Map<StripKind, StripLayout> strips) => {
  for (final entry in strips.entries) entry.key.name: entry.value.toJson(),
};

Map<StripKind, StripLayout> stripsFromJson(Object? json) => {
  if (json is Map)
    for (final kind in StripKind.values)
      if (json[kind.name] case final Map data)
        kind: ?StripLayout.tryFromJson(data),
};

Map<String, StripLayout> channelStripsFromJson(Object? json) => {
  if (json is Map)
    for (final MapEntry(:key, :value) in json.entries)
      if (key is String && key.isNotEmpty && value is Map)
        key: ?StripLayout.tryFromJson(value),
};

class StripLayout {
  static const int version = 1;
  static const double defaultFaderWeight = 3.0;

  static const List<StripElement> defaultOrder = [
    StripElement.source,
    StripElement.processing,
    StripElement.automix,
    StripElement.sends,
    StripElement.pan,
    StripElement.groups,
    StripElement.buttons,
    StripElement.mute,
    StripElement.fader,
    StripElement.solo,
    StripElement.nameplate,
  ];

  static final _defaultVisible = {
    for (final row in StripElement.values)
      if (!row.optional) row,
  };

  final List<StripElement> order;
  final Set<StripElement> visible;
  final double faderWeight;
  static const fullPreview = {
    StripPreview.gain,
    StripPreview.eq,
    StripPreview.gate,
    StripPreview.comp,
  };

  final Set<StripPreview> previews;
  final bool showArtwork;
  final bool showNumber;
  final bool showPhantom;
  final bool showScale;

  /// The gain in dB above its track.
  final bool showGainValue;

  /// Solo beside Mute on a phone on its side, where there is one row for both.
  final bool soloSideways;

  /// The mixes the sends row shows, by the mixer's own key. Empty shows the
  /// first one; a mix another mixer does not have is passed over there.
  final List<String> sends;

  /// Signed adjustments from automatic sizing towards each row's physical
  /// minimum or maximum. Unspecified rows keep the responsive defaults.
  final Map<StripElement, double> sizes;

  const StripLayout({
    required this.order,
    required this.visible,
    this.faderWeight = defaultFaderWeight,
    this.previews = fullPreview,
    this.sizes = const {},
    this.showArtwork = true,
    this.showNumber = true,
    this.showPhantom = true,
    this.showScale = true,
    this.showGainValue = false,
    this.soloSideways = false,
    this.sends = const [],
  });

  factory StripLayout.defaults() =>
      StripLayout(order: defaultOrder, visible: _defaultVisible);

  static final standard = StripLayout.defaults();

  /// Everything on: the full console strip.
  static StripLayout get full => StripLayout.defaults();

  /// Just the essentials for a small surface: fader, meter, mute, name.
  static StripLayout get essential => const StripLayout(
    order: defaultOrder,
    visible: {
      StripElement.fader,
      StripElement.meter,
      StripElement.mute,
      StripElement.nameplate,
    },
  );

  /// Monitor mix: levels first, no processing preview or pan.
  static StripLayout get monitor => const StripLayout(
    order: defaultOrder,
    faderWeight: 2.0,
    visible: {
      StripElement.fader,
      StripElement.meter,
      StripElement.mute,
      StripElement.solo,
      StripElement.nameplate,
    },
  );

  /// Phone-sized strip: compact processing preview, fader-led.
  static StripLayout get phone => const StripLayout(
    order: defaultOrder,
    faderWeight: 4.0,
    previews: {StripPreview.eq},
    visible: {
      StripElement.processing,
      StripElement.mute,
      StripElement.fader,
      StripElement.meter,
      StripElement.nameplate,
    },
  );

  /// Ordered rows with a place in the strip. The fused meter has no row, so
  /// it never appears here even when visible.
  List<StripElement> get rows => [
    for (final el in order)
      if (el.hasOwnRow) el,
  ];

  /// Ordered, visible elements with a row of their own.
  List<StripElement> get visibleOrder => [
    for (final el in order)
      if (el.hasOwnRow && shows(el)) el,
  ];

  /// Whether the element participates in the strip. Mandatory elements stay
  /// present even if a hand-edited payload omitted them.
  bool shows(StripElement element) =>
      element.mandatory || visible.contains(element);

  /// The meter is fused into the fader, so both must be present.
  bool get showMeter => shows(StripElement.meter) && shows(StripElement.fader);

  /// All row elements exactly once, in [values] order. A missing one goes
  /// after the row it follows by default. Fused elements are not rows.
  static List<StripElement> normalizeOrder(Iterable<StripElement> values) {
    final parsed = <StripElement>[];
    for (final element in values) {
      if (element.hasOwnRow && !parsed.contains(element)) parsed.add(element);
    }
    for (final (index, element) in defaultOrder.indexed) {
      if (parsed.contains(element)) continue;
      parsed.insert(
        index == 0 ? 0 : parsed.indexOf(defaultOrder[index - 1]) + 1,
        element,
      );
    }
    return parsed;
  }

  StripLayout withOrder(Iterable<StripElement> next) =>
      copyWith(order: normalizeOrder(next));

  /// Set visibility through the model, so mandatory rows can never be hidden.
  StripLayout withVisibility(StripElement element, bool isVisible) {
    if (element.mandatory && !isVisible) return this;
    final next = {...visible};
    if (isVisible) {
      next.add(element);
    } else {
      next.remove(element);
    }
    return copyWith(visible: next);
  }

  double adjustment(StripElement row) => sizes[row] ?? 0;

  StripLayout withSize(StripElement row, double value) {
    final next = {...sizes};
    if (value.abs() < .001) {
      next.remove(row);
    } else {
      next[row] = value.clamp(-1.0, 1.0);
    }
    return copyWith(sizes: next, faderWeight: defaultFaderWeight);
  }

  StripLayout withPreview(StripPreview part, bool on) {
    final next = {...previews};
    if (on) {
      next.add(part);
    } else {
      next.remove(part);
    }
    // Keep the last choice ready for when the rack is turned back on.
    if (next.isEmpty) return withVisibility(StripElement.processing, false);
    return copyWith(previews: next);
  }

  /// This one with the parts [other] shows. The order and the heights of the
  /// rows stay, so strips side by side line up.
  StripLayout withParts(StripLayout other) => copyWith(
    visible: other.visible,
    previews: other.previews,
    showArtwork: other.showArtwork,
    showNumber: other.showNumber,
    showPhantom: other.showPhantom,
    showScale: other.showScale,
    showGainValue: other.showGainValue,
    soloSideways: other.soloSideways,
    sends: other.sends,
  );

  /// This one with everything [other] shows as well. [sends] are those of both.
  StripLayout including(StripLayout other, {required List<String> sends}) =>
      copyWith(
        visible: {...visible, ...other.visible},
        previews: {
          if (shows(StripElement.processing)) ...previews,
          if (other.shows(StripElement.processing)) ...other.previews,
          // Without the row its last choice stays.
          if (!shows(StripElement.processing) &&
              !other.shows(StripElement.processing))
            ...previews,
        },
        showArtwork: showArtwork || other.showArtwork,
        showNumber: showNumber || other.showNumber,
        showPhantom: showPhantom || other.showPhantom,
        showScale: showScale || other.showScale,
        showGainValue: showGainValue || other.showGainValue,
        soloSideways: soloSideways || other.soloSideways,
        sends: sends,
      );

  StripLayout copyWith({
    List<StripElement>? order,
    Set<StripElement>? visible,
    double? faderWeight,
    Set<StripPreview>? previews,
    Map<StripElement, double>? sizes,
    bool? showArtwork,
    bool? showNumber,
    bool? showPhantom,
    bool? showScale,
    bool? showGainValue,
    bool? soloSideways,
    List<String>? sends,
  }) => StripLayout(
    order: order ?? this.order,
    visible: visible ?? this.visible,
    faderWeight: faderWeight ?? this.faderWeight,
    previews: previews ?? this.previews,
    sizes: sizes ?? this.sizes,
    showArtwork: showArtwork ?? this.showArtwork,
    showNumber: showNumber ?? this.showNumber,
    showPhantom: showPhantom ?? this.showPhantom,
    showScale: showScale ?? this.showScale,
    showGainValue: showGainValue ?? this.showGainValue,
    soloSideways: soloSideways ?? this.soloSideways,
    sends: sends ?? this.sends,
  );

  Map<String, Object> toJson() => {
    'version': version,
    'order': [for (final el in order) el.key],
    'visible': [for (final el in visible) el.key],
    'faderWeight': faderWeight,
    'compactProcessing':
        previews.length == 1 && previews.contains(StripPreview.eq),
    'previews': [for (final part in previews) part.name],
    'sizes': {for (final e in sizes.entries) e.key.key: e.value},
    'showArtwork': showArtwork,
    'showNumber': showNumber,
    'showPhantom': showPhantom,
    'showScale': showScale,
    'showGainValue': showGainValue,
    'soloSideways': soloSideways,
    'sends': sends,
  };

  static StripLayout? tryDecode(String? raw) {
    try {
      final decoded = jsonDecode(raw ?? 'null');
      return decoded is Map ? tryFromJson(decoded) : null;
    } catch (_) {
      return null;
    }
  }

  static StripLayout? tryFromJson(Map<dynamic, dynamic> json) {
    try {
      return StripLayout.fromJson(json);
    } catch (_) {
      return null;
    }
  }

  factory StripLayout.fromJson(Map<dynamic, dynamic> json) {
    if ((json['version'] as num?)?.toInt() != version) {
      throw const FormatException('unsupported strip layout version');
    }
    List<StripElement> parseOrder(Object? value) {
      if (value is! List) return defaultOrder;
      final parsed = <StripElement>[];
      for (final entry in value) {
        final element = StripElement.fromKey(entry);
        if (element != null) parsed.add(element);
      }
      return normalizeOrder(parsed);
    }

    final order = parseOrder(json['order']);
    final visibleRaw = json['visible'];
    final Set<StripElement> visible;
    if (visibleRaw is! List) {
      visible = StripLayout.defaults().visible;
    } else {
      final parsed = <StripElement>{};
      for (final entry in visibleRaw) {
        final element = StripElement.fromKey(entry);
        if (element != null) parsed.add(element);
      }
      parsed.addAll(StripElement.values.where((element) => element.mandatory));
      visible = parsed;
    }
    final parts = json['previews'];
    final previews = {
      for (final part in StripPreview.values)
        if (parts is List &&
            (parts.contains(part.name) ||
                // Gate and compressor used to be one part.
                parts.contains('dynamics') &&
                    (part == StripPreview.gate || part == StripPreview.comp)))
          part,
    };
    final rawSizes = json['sizes'];
    final sizes = <StripElement, double>{};
    if (rawSizes is Map) {
      for (final row in order) {
        final adjustment = rawSizes[row.key];
        if (adjustment is num && adjustment.isFinite && adjustment != 0) {
          sizes[row] = adjustment.toDouble().clamp(-1.0, 1.0);
        }
      }
    }
    final weight =
        (json['faderWeight'] as num?)?.toDouble() ?? defaultFaderWeight;
    return StripLayout(
      order: order,
      visible: visible,
      faderWeight: weight.clamp(1.0, 6.0),
      previews: previews.isNotEmpty
          ? previews
          : json['compactProcessing'] == true
          ? const {StripPreview.eq}
          : fullPreview,
      sizes: sizes,
      showArtwork: json['showArtwork'] != false,
      showNumber: json['showNumber'] != false,
      showPhantom: json['showPhantom'] != false,
      showScale: json['showScale'] != false,
      showGainValue: json['showGainValue'] == true,
      soloSideways: json['soloSideways'] == true,
      sends: json['sends'] is List
          ? List.unmodifiable(
              (json['sends'] as List).whereType<String>().toSet(),
            )
          : const [],
    );
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is StripLayout &&
          listEquals(order, other.order) &&
          listEquals(sends, other.sends) &&
          visible.length == other.visible.length &&
          visible.containsAll(other.visible) &&
          faderWeight == other.faderWeight &&
          showArtwork == other.showArtwork &&
          showNumber == other.showNumber &&
          showPhantom == other.showPhantom &&
          showScale == other.showScale &&
          showGainValue == other.showGainValue &&
          soloSideways == other.soloSideways &&
          previews.length == other.previews.length &&
          previews.containsAll(other.previews) &&
          sizes.length == other.sizes.length &&
          sizes.entries.every((e) => other.sizes[e.key] == e.value);

  @override
  int get hashCode => Object.hash(
    Object.hashAll(order),
    Object.hashAllUnordered(visible),
    faderWeight,
    showArtwork,
    showNumber,
    showPhantom,
    showScale,
    showGainValue,
    soloSideways,
    Object.hashAll(sends),
    Object.hashAllUnordered(previews),
    Object.hashAllUnordered(
      sizes.entries.map((e) => Object.hash(e.key, e.value)),
    ),
  );
}
