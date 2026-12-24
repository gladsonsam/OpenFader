part of 'controller.dart';

/// What this mixer has, for layouts that go to another one or come from there.
extension LayoutPlaces on MixerController {
  /// Null until the mixer is read.
  LayoutHere? get layoutPlace {
    final engine = store.engine;
    if (_disposed || !engine.capsReady || engine.strips.isEmpty) return null;
    final parts = <String, LayoutPart>{}, titles = <String, String>{};
    String? main;
    for (final family in engine.topology) {
      final first = family['first'], count = family['count'];
      if (first is! int || count is! int) continue;
      final kind = '${family['kind'] ?? ''}';
      final word = '${family['name_prefix'] ?? family['label'] ?? ''}';
      for (final strip in engine.strips) {
        final index = strip.ch - first;
        if (index < 0 || index >= count || !engine.hasConnector(strip.ch)) {
          continue;
        }
        if (kind == 'main') main ??= strip.key;
        parts[strip.key] = LayoutPart(
          kind,
          word,
          index + 1,
          store.identityPending(strip.ch, 'name') ? '' : strip.name,
        );
        titles[strip.key] = layerChannel(engine, strip).name;
      }
    }
    final mainKey = main ?? 'main';
    parts.putIfAbsent(mainKey, () => LayoutPart('main', 'main', 1, ''));

    final sends = store.stripSends;
    final numbered = {for (final send in sends) send.key: send.short};
    void mix(String key, String name) {
      // Most mixes are a strip as well.
      final parted = key.split('/');
      parts.putIfAbsent(
        key,
        () => LayoutPart(
          parted.first == 'fx' ? 'fxsnd' : parted.first,
          parted.first,
          int.tryParse(parted.last) ?? 1,
          name == numbered[key] ? '' : name,
        ),
      );
      titles.putIfAbsent(key, () => name);
    }

    final mixes = <String, String>{};
    for (final row in store.busRows) {
      final key = LayoutHere.mixKey(row.id, mainKey);
      mixes[key] = row.id;
      mix(key, row.name);
    }
    for (final send in sends) {
      mix(send.key, send.name);
    }

    var effects = false;
    for (final target in buttonTargets?.targets ?? const <ButtonTarget>[]) {
      final ButtonTarget(:kind, :name, :place) = target;
      if (kind != ButtonKind.effect && kind != ButtonKind.tap) continue;
      if (kind == ButtonKind.effect) effects = true;
      final key = '${kind.name}:${target.key}';
      final number = RegExp(r'\d+').firstMatch(place ?? target.key)?[0];
      parts[key] = LayoutPart(
        kind.name,
        kind.name,
        int.tryParse(number ?? '') ?? 1,
        // The type of the effect, without the slot it is in.
        place == null ? name : name.replaceFirst(place, ''),
      );
      titles[key] = name;
    }
    return LayoutHere(
      engine.driver,
      engine.model,
      mainKey,
      parts,
      strips: {for (final strip in engine.strips) strip.key},
      mixes: mixes,
      sends: {for (final send in sends) send.key},
      titles: titles,
      muteGroups: muteGroupCount,
      effects: effects,
    );
  }

  /// Makes [file] fit this mixer. Null until the mixer is read.
  LayoutFit? layoutFit(LayoutFile file) => switch (layoutPlace) {
    final here? => LayoutFit(file.setup, file.from, here),
    null => null,
  };

  /// A setup that came from another mixer, made to fit this one. Null for one
  /// that was made here.
  LayoutFit? setupFit(LayoutSetup setup) => switch (setup.file) {
    final file? when file.from != null =>
      layoutFit(file) ?? (throw StateError('Wait until the mixer is read.')),
    _ => null,
  };
}
