part of 'controller.dart';

/// Where a channel is without its group, and where the group put it. Until the
/// mixer answers it can still be at [set] and not where it was asked to go.
typedef _GroupMember = ({double start, double set, double asked});

/// One fader for several channels that keeps what is between them, as a DCA
/// does. It moves the levels of one mix, so it trims sends while the faders
/// show sends. The app does this by itself, so it works on every mixer.
class GroupFader {
  GroupFader._(this._mixer, this._scope, this._mix, this._keys, this._id) {
    _read();
  }
  final MixerController _mixer;
  final String _scope, _mix, _id;
  final List<String> _keys;

  /// How far the group is from the levels its channels started at, in dB.
  double _total = 0;
  final _members = <String, _GroupMember>{};

  /// The channels this group muted, to leave others muted later.
  final _muted = <String>{};
  final _held = <int>{};
  late final _level = ValueNotifier<double>(dbToPos(_total));

  AppStore get _store => _mixer.store;
  Object get key => (_scope, _id);

  /// The [_total] as a place on a fader.
  ValueListenable<double> get level => _level;

  List<MixerChannel> get channels => _mixer.groupMembers(_keys);

  /// A level is not read yet. Moving the others would change the balance.
  bool get waiting => channels.any((c) => _store.mixerFaderPending(c.channel!));

  bool _canMove(MixerChannel channel) =>
      _store.canEditMixerFader(channel.channel!);
  bool get canMove => _mixer.connected && !waiting && channels.any(_canMove);

  static double get _top => posToDb(1);

  /// The mixer rounds a level to its own steps.
  static bool _stays(_GroupMember member, double now) =>
      (member.set - now).abs() <= .004 || (member.asked - now).abs() <= .01;

  /// Starts to move, from where the channels are now. The result takes levels
  /// of the group in dB until the mixer or the open mix changes.
  bool Function(double db)? begin() {
    if (!canMove) return null;
    final store = _store;
    final session = store.engine.session, access = store.controlAccessEpoch;
    bool current() =>
        !_mixer._disposed &&
        _mixer.connected &&
        store.mixerFaderDestination == _mix &&
        store.engine.session == session &&
        store.controlAccessEpoch == access;
    if (!current()) return null;
    final moving = channels.where(_canMove).toList();
    for (final channel in moving) {
      final now = store.mixerFaderOf(channel.channel!).value;
      if (!now.isFinite) continue;
      final known = _members[channel.key];
      // Someone moved it by itself. That is its place in the group now.
      if (known != null && _stays(known, now)) continue;
      final level = faderDb(now);
      _members[channel.key] = (
        start: _total.isFinite ? level - _total : level,
        set: now,
        asked: now,
      );
    }
    return (db) {
      if (db.isNaN || !current()) return false;
      _total = db;
      for (final channel in moving) {
        final member = _members[channel.key];
        if (member == null) continue;
        // One at the end of its travel keeps its place in the group.
        final to = math.min(member.start + db, _top);
        _mixer._setQuietly(
          channel,
          to <= -90
              ? double.negativeInfinity
              : double.parse(to.toStringAsFixed(1)),
        );
        _members[channel.key] = (
          start: member.start,
          set: store.mixerFaderOf(channel.channel!).value,
          asked: dbToPos(to),
        );
      }
      _level.value = dbToPos(db);
      return true;
    };
  }

  /// Takes places on the scale of a fader.
  ValueChanged<double> beginPosition() {
    final move = begin();
    return (position) => move?.call(MixerFaderScale.db(position.clamp(0, 1)));
  }

  /// A small move that is not a drag.
  void step(double position) {
    beginPosition()(position);
    _save();
  }

  FineFaderMove? beginFine(double initial) {
    final move = begin();
    if (move == null) return null;
    var at = initial;
    return (travel, {nudge}) {
      at = faderFromDrag(at, travel, 1, true);
      // One small step from silence is still silence on this scale.
      if (nudge == true && !posToDb(at).isFinite) {
        at = faderFromDrag(at, travel, 1, true);
      }
      if (!move(posToDb(at))) return null;
      if (nudge != null) _save();
      return _level.value;
    };
  }

  /// Every channel back to where it is without the group.
  void reset() {
    begin()?.call(0);
    _save();
  }

  /// Keeps where it is now, after moves that are not a drag.
  void settle() => _save();

  void held(int pointer, bool down) {
    _mixer.setFaderHeld(pointer, down);
    if (down) {
      _held.add(pointer);
    } else if (_held.remove(pointer) && _held.isEmpty) {
      _save();
    }
  }

  /// Once all channels were moved by something else, such as a scene, the group
  /// has nothing to bring back and starts again.
  void check() {
    if (_mixer._disposed ||
        _held.isNotEmpty ||
        _total == 0 ||
        !_mixer.connected ||
        _store.mixerFaderDestination != _mix ||
        waiting) {
      return;
    }
    var moved = false;
    for (final channel in channels) {
      final member = _members[channel.key];
      final now = _store.mixerFaderOf(channel.channel!).value;
      if (member == null || !member.start.isFinite || !now.isFinite) continue;
      if (_stays(member, now)) return;
      moved = true;
    }
    if (!moved) return;
    _total = 0;
    _members.clear();
    _level.value = dbToPos(0);
  }

  // --- mute -------------------------------------------------------------------
  /// Whether every channel can be muted from here.
  bool get offersMute =>
      channels.every((c) => _store.muteOpen(c.channel!));

  List<MixerChannel> get _mutes => [
    for (final channel in channels)
      if (!_mixer.muteLocked(channel)) channel,
  ];
  bool get canMute =>
      _mixer.connected &&
      _mutes.any((c) => _store.controlReadyNote(c.channel!).value & 2 != 0);
  bool get muted {
    final mutes = _mutes;
    return mutes.isNotEmpty &&
        mutes.every((c) => _store.muteOf(c.channel!).value);
  }

  /// Mutes all, or opens the ones that this group muted.
  void toggleMute() {
    if (!canMute || _store.mixerFaderDestination != _mix) return;
    final on = !muted, mutes = _mutes;
    bool isMuted(MixerChannel c) => _store.muteOf(c.channel!).value;
    _muted.removeWhere((key) => !mutes.any((c) => c.key == key && isMuted(c)));
    final change = on
        ? mutes.where((c) => !isMuted(c)).toList()
        : [
            for (final c in mutes)
              if (_muted.isEmpty || _muted.contains(c.key)) c,
          ];
    for (final channel in change) {
      _store.setMute(channel.channel!, on);
      if (isMuted(channel) != on) continue;
      on ? _muted.add(channel.key) : _muted.remove(channel.key);
    }
    _save();
  }

  // --- saved ------------------------------------------------------------------
  /// Null is a level that is all the way down.
  static double? _write(double db) => db.isFinite ? db : null;
  static double _db(Object? saved) =>
      saved is num ? saved.toDouble() : double.negativeInfinity;

  static const _most = 64;

  void _read() {
    final saved = PrefsService.instance.groupFaders(_scope)[_id];
    if (saved is! Map) return;
    _total = _db(saved['total']);
    if (saved['members'] case final Map members) {
      for (final MapEntry(:key, :value) in members.entries) {
        if (value case [final start, final num set, final num asked]) {
          _members['$key'] = (
            start: _db(start),
            set: set.toDouble(),
            asked: asked.toDouble(),
          );
        }
      }
    }
    if (saved['muted'] case final List muted) {
      _muted.addAll(muted.whereType<String>());
    }
  }

  void _save() {
    if (_mixer._disposed) return;
    final all = PrefsService.instance.groupFaders(_scope)..remove(_id);
    if (_total != 0 || _muted.isNotEmpty) {
      while (all.length >= _most) {
        all.remove(all.keys.first);
      }
      all[_id] = {
        'total': _write(_total),
        'members': {
          for (final MapEntry(:key, :value) in _members.entries)
            key: [_write(value.start), value.set, value.asked],
        },
        'muted': [..._muted],
      };
    }
    unawaited(
      PrefsService.instance.setGroupFaders(_scope, all).catchError((_) {}),
    );
  }
}

extension GroupFaders on MixerController {
  /// The strips of a group that are on this mixer, each once.
  List<MixerChannel> groupMembers(Iterable<String> keys) => {
    for (final key in keys)
      if (pieceStrip(key) case final strip?
          when strip.channel != null && !strip.master)
        strip.key: strip,
  }.values.toList();

  /// The group fader of a piece in the mix that is open. The same channels are
  /// the same group on every page.
  GroupFader groupFader(PagePiece tile) => groupFaderOf(tile.members);

  GroupFader groupFaderOf(List<String> members) {
    final scope = mixerScope, mix = store.mixerFaderDestination;
    final keys = [...members]..sort();
    final id = jsonEncode([mix, ...keys]);
    return _groupFaders[(scope, id)] ??= GroupFader._(
      this,
      scope,
      mix,
      keys,
      id,
    );
  }

  /// The given name of a group, or its first channel and how many more.
  String groupName(PagePiece tile) {
    if (tile.caption.isNotEmpty) return tile.caption;
    final names = [
      for (final member in groupMembers(tile.members)) member.name,
    ];
    return switch (names) {
      [] => musicianStripName(tile.members.first),
      [final name] => name,
      [final name, ...final more] => '$name +${more.length}',
    };
  }
}
