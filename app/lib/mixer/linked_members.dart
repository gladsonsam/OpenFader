part of 'controller.dart';

typedef MixerMember = ({
  String number,
  String name,
  bool active,
  VoidCallback? select,
});

/// One fader slot can represent two independent strips. Visibility comes
/// from the current bank, custom layer or spill before folding the pair.
extension LinkedMembers on MixerController {
  Set<(String, String)> get _seconds =>
      _spill == null ? _secondMembers : _spillSeconds;

  (Strip, Strip)? _pair(int ch, Map<int, Strip> visible) {
    final ids = _linkedPair(ch);
    if (ids == null || ids.length != 2 || !ids.contains(ch)) return null;
    final a = visible[ids.first], b = visible[ids.last];
    if (a == null ||
        b == null ||
        a.key == b.key ||
        !listEquals(_linkedPair(ch == a.ch ? b.ch : a.ch), ids)) {
      return null;
    }
    final spill = _spill;
    if (spill is MonitorSpill &&
        !listEquals(spill.menu.levelScope(a.key), [a.key, b.key])) {
      return null;
    }
    return (a, b);
  }

  void _rememberMember(int ch) {
    if (_linkedPair(ch) == null) return;
    final pair = _pair(ch, {for (final s in _viewMembers) s.ch: s});
    if (pair == null) return;
    final key = (pair.$1.key, pair.$2.key);
    if (ch == pair.$2.ch) {
      _seconds.add(key);
    } else {
      _seconds.remove(key);
    }
  }

  Iterable<Strip> _projectMembers({bool expand = false}) sync* {
    final strips = _viewMembers;
    final visible = {for (final s in strips) s.ch: s};
    for (final strip in strips) {
      final pair = _pair(strip.ch, visible);
      if (pair == null) {
        yield strip;
        continue;
      }
      final (a, b) = pair;
      if (strip.ch != a.ch) continue;
      if (expand) {
        yield a;
        yield b;
      } else if (_selectedKey == b.key ||
          _selectedKey != a.key && _seconds.contains((a.key, b.key))) {
        yield b;
      } else {
        yield a;
      }
    }
  }

  List<Strip> get _effectiveStrips {
    final projected = _projectMembers().toList(growable: false);
    final entry = _spill;
    if (entry is MonitorSpill &&
        projected.length != entry.menu.levelKeys(entry.group.strips).length) {
      return const [];
    }
    return projected;
  }
  Iterable<Strip> get _processingMembers => _projectMembers(expand: true);

  int _memberPageIndex(Strip target) {
    final visible = {for (final s in _viewMembers) s.ch: s};
    final pair = _pair(target.ch, visible);
    return _effectiveStrips.indexWhere(
      (s) =>
          s.key == target.key ||
          pair != null && (s.key == pair.$1.key || s.key == pair.$2.key),
    );
  }

  Object get _memberScope => (
    store.connectionEpoch,
    store.engine.syncEpoch,
    // The strips stay as they are after a console setting changed.
    store.levelAccessEpoch,
    store.bank,
    store.masterProcessingTarget,
    activeLayer.id,
    _spill?.id,
  );

  List<MixerMember> linkedMembers(MixerChannel channel) {
    final ch = channel.channel;
    if (channel.master || ch == null || _linkedPair(ch) == null) {
      return const [];
    }
    final visible = {for (final s in _viewMembers) s.ch: s};
    final pair = _pair(ch, visible);
    if (visible[ch]?.key != channel.key) return const [];
    if (pair == null) {
      return [
        (
          number: _singleNumber(visible[ch]!),
          name: channel.name,
          active: true,
          select: null,
        ),
      ];
    }
    final scope = _memberScope;
    return [
      for (final member in [pair.$1, pair.$2])
        (
          number: _singleNumber(member),
          name: store.engine.givenName(member),
          active: member.key == channel.key,
          select: () {
            if (_disposed || scope != _memberScope) return;
            final live = {for (final s in _viewMembers) s.ch: s};
            final now = _pair(ch, live);
            if (now == null ||
                now.$1.key != pair.$1.key ||
                now.$2.key != pair.$2.key ||
                live[member.ch]?.key != member.key) {
              return;
            }
            select(_channel(live[member.ch]!));
          },
        ),
    ];
  }
}
