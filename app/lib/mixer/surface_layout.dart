import 'dart:convert';

import 'strip_layout.dart';

/// Local presentation only. Never persist audio values or access grants here.
class SurfaceLayout {
  static const widths = [0, 72, 80, 96, 112, 128, 144];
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
    final width = data['width'];
    return SurfaceLayout(
      width: width is int && widths.contains(width) ? width : 0,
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

  static SurfaceLayout decode(String? raw) {
    try {
      final data = jsonDecode(raw ?? '{}');
      if (data is Map) return SurfaceLayout.fromJson(data);
    } on FormatException {
      // A malformed local layout leaves the standard mixer available.
    }
    return const SurfaceLayout();
  }
}

class SavedSurface {
  final String name;
  final SurfaceLayout surface;
  final StripLayout strip;
  const SavedSurface(this.name, this.surface, this.strip);

  static String encode(List<SavedSurface> layouts) => jsonEncode([
    for (final l in layouts)
      {
        'name': l.name,
        'surface': l.surface.toJson(),
        'strip': l.strip.encode(),
      },
  ]);

  static List<SavedSurface> decode(String? raw) {
    final layouts = <SavedSurface>[];
    try {
      final data = jsonDecode(raw ?? '[]');
      if (data is! List) return layouts;
      for (final item in data.whereType<Map>()) {
        final name = item['name'];
        final surface = item['surface'];
        final strip = item['strip'];
        if (name is! String ||
            name.trim().isEmpty ||
            surface is! Map ||
            strip is! String) {
          continue;
        }
        final parsed = StripLayout.tryDecode(strip);
        if (parsed != null) {
          layouts.add(
            SavedSurface(name, SurfaceLayout.fromJson(surface), parsed),
          );
        }
      }
    } on FormatException {
      return const [];
    }
    return layouts;
  }
}
