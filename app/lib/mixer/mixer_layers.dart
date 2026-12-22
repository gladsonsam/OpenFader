import 'dart:convert';

import '../engine.dart' show EngineState, Strip;
import 'musician_layout.dart';

/// Custom mixer layers (P3): named channel sets with their own density.
///
/// The built-in [MixerLayer.all] layer follows bank paging exactly as before;
/// user layers carry an explicit [channelKeys] order and their own
/// [stripsPerPage]. The master strip is never part of a layer - it stays
/// fixed on the mixer page regardless of the active layer.
/// [unavailable] says why a saved channel cannot be used on this mixer.
typedef LayerChannelOption = ({
  String key,
  String name,
  String? source,
  String? unavailable,
});

const noInputReason = 'No input on this mixer';

/// Use the mixer's strip families for display only. Saved layouts and
/// gestures always refer to the exact key, including non-numeric keys.
LayerChannelOption layerChannel(EngineState engine, Strip strip) {
  final name = strip.name.trim();
  String? label;
  for (final family in engine.topology) {
    final first = family['first'], count = family['count'];
    if (first is! int || count is! int) continue;
    final offset = strip.ch - first;
    if (offset < 0 || offset >= count) continue;
    final keys = family['strip_keys'];
    if (keys is List && (keys.length <= offset || keys[offset] != strip.key)) {
      continue;
    }
    final prefix = family['name_prefix'], title = family['label'];
    if (count == 1 && title is String && title.trim().isNotEmpty) {
      label = title.trim();
    } else if (prefix is String && prefix.trim().isNotEmpty) {
      final words = prefix.trim().replaceAllMapped(
        RegExp(r'([a-z])([A-Z])'),
        (m) => '${m[1]} ${m[2]}',
      );
      label = '${words.toUpperCase()} ${offset + 1}';
    }
    break;
  }
  final source = label ?? strip.key;
  final unnamed = name.isEmpty || name == strip.key;
  return (
    key: strip.key,
    name: unnamed ? source : name,
    source: unnamed || name.toLowerCase() == source.toLowerCase()
        ? null
        : source,
    unavailable: engine.hasConnector(strip.ch) ? null : noInputReason,
  );
}

List<LayerChannelOption> layerChannels(EngineState engine) => [
  for (final strip in engine.strips)
    if (strip.key != 'main' &&
        engine.hasConnector(strip.ch) &&
        !engine.topology.any((family) {
          if (family['kind'] != 'main') return false;
          final first = family['first'], count = family['count'];
          return first is int &&
              count is int &&
              strip.ch >= first &&
              strip.ch < first + count;
        }))
      layerChannel(engine, strip),
];

class MixerLayer {
  static const int version = 1;

  /// Reserved id of the built-in layer. Never persisted in the layers list.
  static const String allLayerId = 'all';

  static const int minStripsPerPage = 4;
  static const int maxStripsPerPage = 12;
  static const int defaultStripsPerPage = 8;

  /// Densities offered by the layer editor stepper.
  static const List<int> stripsPerPageOptions = [4, 6, 8, 12];

  final String id;
  final String name;
  final List<String> channelKeys;
  final int stripsPerPage;
  // Optional free-text device tag (e.g. "X32", "DL32S") shown beside the
  // layer. It labels the layer; it does not filter layers by mixer. Binding a
  // layer to a desk model is future work, so the tag stays unstructured and a
  // later migration can adopt it without a codec break.
  final String? deviceHint;
  // Arranged controls for each mixer. A shared copy is filed under the
  // driver and model only, so it never carries the name of a console.
  final Map<String, MusicianLayout> arrangements;

  const MixerLayer({
    required this.id,
    required this.name,
    required this.channelKeys,
    this.stripsPerPage = defaultStripsPerPage,
    this.deviceHint,
    this.arrangements = const {},
  });

  /// The built-in layer: follows bank paging as today.
  factory MixerLayer.all() => const MixerLayer(
        id: allLayerId,
        name: 'All',
        channelKeys: [],
      );

  bool get isAll => id == allLayerId;

  /// Driver and model, without the part that names one mixer.
  static String? _modelOf(String? endpoint) {
    if (endpoint == null) return null;
    List<Object?> parts = endpoint.split(':');
    if (endpoint.startsWith('[')) {
      try {
        parts = jsonDecode(endpoint) as List;
      } catch (_) {
        return null;
      }
    }
    return parts.length < 3 ? null : '${parts[0]}:${parts[1]}';
  }

  /// Controls arranged for this mixer, or shared for its model.
  MusicianLayout? arrangementFor(String? endpoint) =>
      arrangements[endpoint] ?? arrangements[_modelOf(endpoint)];

  MixerLayer withArrangement(String endpoint, MusicianLayout? layout) {
    final next = {...arrangements};
    if (layout == null) {
      next
        ..remove(endpoint)
        ..remove(_modelOf(endpoint));
    } else {
      next[endpoint] = layout;
    }
    return copyWith(arrangements: next);
  }

  /// A copy for another device. The controls arranged for [endpoint] win over
  /// those for another mixer of the same model.
  MixerLayer shared(String? endpoint) => copyWith(arrangements: {
        for (final entry in arrangements.entries)
          _modelOf(entry.key) ?? entry.key: entry.value,
        ?_modelOf(endpoint): ?arrangementFor(endpoint),
      });

  String summaryFor(String? endpoint) {
    final count = arrangementFor(endpoint)?.tiles.length;
    final channels = channelKeys.length;
    final summary = count != null
        ? '$count ${count == 1 ? 'control' : 'controls'}'
        : '${channels == 1 ? '1 channel' : '$channels channels'} · '
            '$effectiveStripsPerPage per page';
    return deviceHint == null ? summary : '$summary · $deviceHint';
  }

  /// Effective density, clamped to the supported range so hand-edited or
  /// older payloads can never break layout.
  int get effectiveStripsPerPage =>
      stripsPerPage.clamp(minStripsPerPage, maxStripsPerPage);

  static String newId() =>
      'layer_${DateTime.now().microsecondsSinceEpoch}';

  MixerLayer copyWith({
    String? id,
    String? name,
    List<String>? channelKeys,
    int? stripsPerPage,
    String? deviceHint,
    Map<String, MusicianLayout>? arrangements,
    bool clearDeviceHint = false,
  }) =>
      MixerLayer(
        id: id ?? this.id,
        name: name ?? this.name,
        channelKeys: channelKeys ?? this.channelKeys,
        stripsPerPage: stripsPerPage ?? this.stripsPerPage,
        arrangements: id != null && id != this.id
            ? const {}
            : arrangements ?? this.arrangements,
        deviceHint:
            clearDeviceHint ? null : (deviceHint ?? this.deviceHint),
      );

  Map<String, Object?> toJson() => {
        'version': version,
        'id': id,
        'name': name,
        'channelKeys': channelKeys,
        'stripsPerPage': stripsPerPage,
        if (deviceHint != null) 'deviceHint': deviceHint,
        if (arrangements.isNotEmpty) 'arrangements': arrangements,
      };

  factory MixerLayer.fromJson(Map<dynamic, dynamic> json) {
    if ((json['version'] as num?)?.toInt() != version) {
      throw const FormatException('unsupported mixer layer version');
    }
    final id = json['id'];
    if (id is! String || id.isEmpty || id == allLayerId) {
      throw const FormatException('invalid mixer layer id');
    }
    final rawName = json['name'];
    final name = rawName is String && rawName.trim().isNotEmpty
        ? rawName.trim()
        : 'Layer';
    // Unknown channel keys are kept here and ignored at resolve time, so a
    // layer survives desk reconfigurations without losing its order.
    final seen = <String>{};
    final keys = <String>[];
    final rawKeys = json['channelKeys'];
    if (rawKeys is List) {
      for (final entry in rawKeys) {
        if (entry is String && entry.isNotEmpty && seen.add(entry)) {
          keys.add(entry);
        }
      }
    }
    final rawDensity = json['stripsPerPage'];
    final density = rawDensity is num
        ? rawDensity.toInt().clamp(minStripsPerPage, maxStripsPerPage)
        : defaultStripsPerPage;
    final rawHint = json['deviceHint'];
    final arrangements = <String, MusicianLayout>{};
    final saved = json['arrangements'];
    if (saved is Map) {
      for (final entry in saved.entries) {
        final key = entry.key;
        if (key is! String || key.isEmpty || key.length > 512) continue;
        final layout = MusicianLayout.decode(entry.value);
        if (layout != null) arrangements[key] = layout;
      }
    }
    final hint = rawHint is String && rawHint.trim().isNotEmpty
        ? rawHint.trim()
        : null;
    return MixerLayer(
      id: id,
      name: name,
      channelKeys: List.unmodifiable(keys),
      stripsPerPage: density,
      deviceHint: hint,
      arrangements: Map.unmodifiable(arrangements),
    );
  }

  static String encodeList(List<MixerLayer> layers) => jsonEncode(layers);

  /// Decodes a persisted layers list. Returns null when the payload is
  /// missing or corrupt (caller falls back to defaults); skips individual
  /// invalid entries so one bad layer never nukes the rest.
  static List<MixerLayer>? tryDecodeList(String? raw) {
    if (raw == null || raw.isEmpty) return null;
    try {
      final decoded = jsonDecode(raw);
      if (decoded is! List) return null;
      final layers = <MixerLayer>[];
      final seenIds = <String>{};
      for (final entry in decoded) {
        if (entry is! Map) continue;
        try {
          final layer = MixerLayer.fromJson(entry);
          if (seenIds.add(layer.id)) layers.add(layer);
        } on FormatException {
          continue;
        }
      }
      return List.unmodifiable(layers);
    } catch (_) {
      return null;
    }
  }

  /// Whether a shared copy would add nothing to this layer.
  bool sameAs(MixerLayer shared) =>
      name == shared.name &&
      _listEquals(channelKeys, shared.channelKeys) &&
      stripsPerPage == shared.stripsPerPage &&
      deviceHint == shared.deviceHint &&
      shared.arrangements.entries.every((entry) =>
          arrangements.entries.any((own) =>
              (own.key == entry.key || _modelOf(own.key) == entry.key) &&
              jsonEncode(own.value) == jsonEncode(entry.value)));

  @override
  bool operator ==(Object other) =>
      other is MixerLayer &&
      id == other.id &&
      name == other.name &&
      _listEquals(channelKeys, other.channelKeys) &&
      stripsPerPage == other.stripsPerPage &&
      deviceHint == other.deviceHint &&
      jsonEncode(arrangements) == jsonEncode(other.arrangements);

  @override
  int get hashCode => Object.hash(
      id, name, Object.hashAll(channelKeys), stripsPerPage, deviceHint,
      jsonEncode(arrangements));
}

/// Built-in layer preset templates (P4).
///
/// Each template carries a display [name] plus lowercase substring
/// [matchers] run against the live strip names/keys. Resolution is a pure
/// function of the current strip list: unknown keys are never produced
/// (only live keys are picked), an empty topology yields an empty layer
/// instead of crashing, and no match at all falls back to the first
/// [fallbackCount] channels so the new layer is never mysteriously empty.
class MixerLayerTemplate {
  final String key;
  final String name;
  final List<String> matchers;
  final int fallbackCount;

  const MixerLayerTemplate({
    required this.key,
    required this.name,
    required this.matchers,
    required this.fallbackCount,
  });

  /// Resolve this template against live [channels] (master already
  /// excluded by the catalog builders). Never throws.
  MixerLayer resolve(List<LayerChannelOption> channels) {
    final picked = <String>[];
    for (final option in channels) {
      final haystack = '${option.name} ${option.key}'.toLowerCase();
      var hit = false;
      for (final matcher in matchers) {
        if (matcher.isNotEmpty && haystack.contains(matcher)) {
          hit = true;
          break;
        }
      }
      if (hit && !picked.contains(option.key)) picked.add(option.key);
    }
    if (picked.isEmpty && channels.isNotEmpty) {
      for (final option in channels) {
        if (picked.length >= fallbackCount) break;
        if (!picked.contains(option.key)) picked.add(option.key);
      }
    }
    return MixerLayer(
      id: MixerLayer.newId(),
      name: name,
      channelKeys: picked,
    );
  }

  static const vocals = MixerLayerTemplate(
    key: 'vocals',
    name: 'Vocals',
    matchers: [
      'voc',
      'vox',
      'vocal',
      'lead',
      'choir',
      'harm',
      'singer',
      'mic',
    ],
    fallbackCount: 4,
  );

  static const drums = MixerLayerTemplate(
    key: 'drums',
    name: 'Drums',
    matchers: [
      'kick',
      'snare',
      'hat',
      'tom',
      'drum',
      'perc',
      'cymbal',
      'overhead',
      'room',
    ],
    fallbackCount: 8,
  );

  static const band = MixerLayerTemplate(
    key: 'band',
    name: 'Band',
    matchers: [
      'gtr',
      'guitar',
      'bass',
      'key',
      'piano',
      'organ',
      'synth',
      'drum',
      'perc',
      'vox',
      'vocal',
      'sax',
      'trumpet',
      'horn',
      'string',
    ],
    fallbackCount: 8,
  );

  static const stream = MixerLayerTemplate(
    key: 'stream',
    name: 'Stream',
    matchers: [
      'stream',
      'usb',
      'record',
      'main',
      'broadcast',
      'phone',
      'bluetooth',
      'mix',
    ],
    fallbackCount: 2,
  );

  static const List<MixerLayerTemplate> all = [
    vocals,
    drums,
    band,
    stream,
  ];
}

/// Layers list plus the selected layer id, as read from prefs. An unknown
/// [activeLayerId] falls back to the built-in All layer.
class MixerLayersState {
  final List<MixerLayer> layers;
  final String activeLayerId;

  const MixerLayersState({
    required this.layers,
    required this.activeLayerId,
  });

  MixerLayer get activeLayer {
    for (final layer in layers) {
      if (layer.id == activeLayerId) return layer;
    }
    return MixerLayer.all();
  }

  bool get isCustomLayerActive => !activeLayer.isAll;
}

bool _listEquals(List<String> a, List<String> b) {
  if (a.length != b.length) return false;
  for (var i = 0; i < a.length; i++) {
    if (a[i] != b[i]) return false;
  }
  return true;
}
