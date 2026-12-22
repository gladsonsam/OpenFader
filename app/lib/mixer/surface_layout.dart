import 'dart:convert';

import 'strip_layout.dart';

/// Keys of the toolbar.
enum BarItem { solo, effects, settings, tools }

/// Parts of the sidebar, in the order it starts with.
enum RailSection {
  groups('Mute groups'),
  pages('Pages'),
  outputs('Outputs');

  final String label;
  const RailSection(this.label);

  static List<RailSection> order(Iterable<RailSection> first) =>
      {...first, ...values}.toList(growable: false);
}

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

  /// Where pages without a place in [pageOrder] go.
  final bool layersFirst;

  /// Keys of pages in the order chosen by hand.
  final List<String> pageOrder;
  final List<RailSection> sections;
  final bool railLeft;
  final bool masterLeft;

  const SurfaceLayout({
    this.width = 0,
    this.pins = const [],
    this.groups = true,
    this.filters = true,
    this.layersFirst = false,
    this.pageOrder = const [],
    this.sections = RailSection.values,
    this.railLeft = false,
    this.masterLeft = false,
  });

  SurfaceLayout copyWith({
    int? width,
    List<String>? pins,
    bool? groups,
    bool? filters,
    List<String>? pageOrder,
    List<RailSection>? sections,
    bool? railLeft,
    bool? masterLeft,
  }) => SurfaceLayout(
    width: width ?? this.width,
    pins: pins ?? this.pins,
    groups: groups ?? this.groups,
    filters: filters ?? this.filters,
    layersFirst: layersFirst,
    pageOrder: pageOrder ?? this.pageOrder,
    sections: sections ?? this.sections,
    railLeft: railLeft ?? this.railLeft,
    masterLeft: masterLeft ?? this.masterLeft,
  );

  Map<String, Object> toJson() => {
    'width': width,
    'pins': pins,
    'groups': groups,
    'filters': filters,
    'layersFirst': layersFirst,
    'pageOrder': pageOrder,
    'sections': [for (final section in sections) section.name],
    'railLeft': railLeft,
    'masterLeft': masterLeft,
  };

  factory SurfaceLayout.fromJson(Map data) {
    final order = data['pageOrder'], sections = data['sections'];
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
      pageOrder: order is List
          ? List.unmodifiable(order.whereType<String>().toSet())
          : const [],
      sections: RailSection.order([
        if (sections is List)
          for (final name in sections)
            ?RailSection.values.where((s) => s.name == name).firstOrNull,
      ]),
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
