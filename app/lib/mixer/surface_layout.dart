import 'dart:convert';

import 'strip_layout.dart';

/// Local presentation only. Never persist audio values or access grants here.
class SurfaceLayout {
  static const minWidth = 52;
  static const maxWidth = 240;

  /// Strip width in points. 0 is automatic.
  static int cleanWidth(Object? width) =>
      width is num && width.isFinite && width > 0
      ? width.round().clamp(minWidth, maxWidth)
      : 0;
  final int width;
  final List<String> pins;
  final bool groups;
  final bool filters;
  final bool layersFirst;
  final bool railLeft;
  final bool masterLeft;

  const SurfaceLayout({
    this.width = 0,
    this.pins = const [],
    this.groups = true,
    this.filters = true,
    this.layersFirst = false,
    this.railLeft = false,
    this.masterLeft = false,
  });

  SurfaceLayout copyWith({
    int? width,
    List<String>? pins,
    bool? groups,
    bool? filters,
    bool? layersFirst,
    bool? railLeft,
    bool? masterLeft,
  }) => SurfaceLayout(
    width: width ?? this.width,
    pins: pins ?? this.pins,
    groups: groups ?? this.groups,
    filters: filters ?? this.filters,
    layersFirst: layersFirst ?? this.layersFirst,
    railLeft: railLeft ?? this.railLeft,
    masterLeft: masterLeft ?? this.masterLeft,
  );

  Map<String, Object> toJson() => {
    'width': width,
    'pins': pins,
    'groups': groups,
    'filters': filters,
    'layersFirst': layersFirst,
    'railLeft': railLeft,
    'masterLeft': masterLeft,
  };

  factory SurfaceLayout.fromJson(Map data) {
    return SurfaceLayout(
      width: cleanWidth(data['width']),
      pins: data['pins'] is List
          ? List.unmodifiable(<String>{
              for (final key in data['pins'] as List)
                if (key is String && key.isNotEmpty && key != 'main') key,
            })
          : const [],
      groups: data['groups'] != false,
      filters: data['filters'] != false,
      layersFirst: data['layersFirst'] == true,
      railLeft: data['railLeft'] == true,
      masterLeft: data['masterLeft'] == true,
    );
  }

  @override
  bool operator ==(Object other) =>
      other is SurfaceLayout &&
      jsonEncode(other.toJson()) == jsonEncode(toJson());

  @override
  int get hashCode => jsonEncode(toJson()).hashCode;
}

class SavedSurface {
  final String name;
  final SurfaceLayout surface;
  final Map<StripKind, StripLayout> strips;
  const SavedSurface(this.name, this.surface, this.strips);

  SavedSurface named(String name) => SavedSurface(name, surface, strips);

  Map<String, Object?> toJson() => {
    'name': name,
    'surface': surface.toJson(),
    'strips': stripsToJson(strips),
  };

  static List<SavedSurface> decodeAll(Object? data) {
    final layouts = <SavedSurface>[];
    if (data is! List) return layouts;
    for (final item in data.whereType<Map>()) {
      final name = item['name'];
      final surface = item['surface'];
      if (name is! String || name.trim().isEmpty || surface is! Map) continue;
      // An earlier version saved one layout for every type of strip.
      final shared = item['strip'];
      final strip = shared is String ? StripLayout.tryDecode(shared) : null;
      layouts.add(
        SavedSurface(name, SurfaceLayout.fromJson(surface), {
          if (strip != null)
            for (final kind in StripKind.values) kind: strip,
          ...stripsFromJson(item['strips']),
        }),
      );
    }
    return layouts;
  }

  @override
  bool operator ==(Object other) =>
      other is SavedSurface &&
      jsonEncode(other.toJson()) == jsonEncode(toJson());

  @override
  int get hashCode => name.hashCode;
}
