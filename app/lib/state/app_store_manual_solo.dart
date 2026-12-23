part of 'app_store.dart';

// Per-writer monitoring. A live bit alone is not proof of ownership.
extension _ManualSolo on _AppStoreContext {
  bool get _guardedSolo => engine.clearSoloScope == 'guarded';

  /// Every solo has to wait, not only those of the same strips.
  bool get _allSolosWait =>
      _soloChangePending && (exclusiveSoloEnabled || !_guardedSolo);

  /// The change that this strip's solo is waiting for. A tap meanwhile counts
  /// once it is through.
  _DestinationEdit? _soloUnderWay(int ch) {
    if (!_soloChangePending || locked) return null;
    final row = exclusiveSoloEnabled ? _exclusiveSoloRow(ch) : _manualSoloRow(ch);
    if (row == null || !_accessDestinationAllowed(row)) return null;
    return _soloEditOf(row);
  }

  DestinationControlVm? _manualSoloRow(int ch) {
    if (!_guardedSolo) return null;
    final key = ch < 0
        ? engine.strips
              .where(
                (s) =>
                    _AppStoreAccess._targetKey(s.key) ==
                    _AppStoreAccess._targetKey(masterProcessingTarget),
              )
              .singleOrNull
              ?.key
        : engine.strips.where((s) => s.ch == ch).singleOrNull?.key;
    if (key == null) return null;
    return engine.destinationControls
        .where(
          (r) => r.target == key && r.surface == 'manual_solo' && r.guardedSolo,
        )
        .singleOrNull;
  }

  bool _manualReady(DestinationControlVm row) =>
      _guardedSolo &&
      !exclusiveSoloEnabled &&
      !_soloPendingFor(row) &&
      row.guardedSolo &&
      row.authority == 'verified' &&
      (row.value == 0 || row.value == 1) &&
      row.allowsValue(row.value == 0 ? 1 : 0) &&
      destinationControlIsCurrent(row);

  bool _ownsManualSolo(DestinationControlVm row) {
    final held = _ownedManualSolos[row.target];
    return held != null &&
        held.value == 1 &&
        held.generation == row.generation &&
        held.epoch == row.epoch &&
        held.revision == row.revision &&
        listEquals(held.members, row.members) &&
        engine.destinationControls.contains(held);
  }

  DestinationControlVm? _manualAction(int? ch) {
    if (!_guardedSolo || exclusiveSoloEnabled) {
      return null;
    }
    if (ch == null) {
      final row = engine.destinationControls
          .where((r) => r.surface == 'solo_clear' && r.guardedSolo)
          .singleOrNull;
      return row != null && row.value == 1 && _manualReady(row) ? row : null;
    }
    final row = _manualSoloRow(ch);
    if (row == null || !_manualReady(row)) return null;
    if (row.value == 0 || _ownsManualSolo(row)) return row;
    // A separate, explicit command is needed to release an external solo.
    final release = engine.destinationControls
        .where(
          (r) =>
              r.surface == 'solo_release' &&
              r.target == row.target &&
              r.value == 1 &&
              r.generation == row.generation &&
              r.revision == row.revision &&
              listEquals(row.members, r.members),
        )
        .singleOrNull;
    return release != null && _manualReady(release) ? release : null;
  }

  void _toggleManualSolo(int ch) {
    final row = _manualAction(ch);
    if (row != null && row.surface == 'manual_solo') _applyManualSolo(row);
  }

  // A pair has one switch on each side but a single activation receipt.
  // Larger permission scopes (e.g. a control group) are not switch pairs.
  List<String> _manualTargets(DestinationControlVm row) =>
      row.members.length == 2 ? row.members : [row.target];

  MixerSoloReview? _reviewManualSolo(int? ch) {
    final row = _manualAction(ch);
    if (row == null || row.surface == 'manual_solo') return null;
    final session = (
      _clientId,
      engine.session,
      engine.syncEpoch,
      controlAccessEpoch,
    );
    final clear = row.surface == 'solo_clear';
    String detail() {
      if (clear) return 'All operators · $_hardSoloCount active';
      return _manualTargets(row)
          .map((key) {
            final strip = engine.strips.where((s) => s.key == key).singleOrNull;
            final identity = strip == null ? null : captureNameTarget(strip.ch);
            final name = identity?.name?.trim() ?? '';
            final number = identity?.label ?? plainKey(key);
            return name.isEmpty || name.toUpperCase() == number.toUpperCase()
                ? number
                : '$number · $name';
          })
          .join('\n');
    }

    final scope = detail();
    return (
      title: clear ? 'Clear all solos?' : 'Release solo?',
      detail: scope,
      action: clear ? 'Clear all' : 'Release',
      confirm: () {
        if (_presetDisposed) return;
        if (session !=
                (
                  _clientId,
                  engine.session,
                  engine.syncEpoch,
                  controlAccessEpoch,
                ) ||
            _manualAction(ch) != row ||
            detail() != scope) {
          _reportControlNotice('Solo was changed elsewhere. Nothing was sent.');
          return;
        }
        _applyManualSolo(row);
      },
    );
  }

  void _applyManualSolo(DestinationControlVm row) {
    if (!_manualReady(row)) return;
    final owner = (_clientId, engine.session, engine.syncEpoch);
    final next = row.value == 1 ? 0.0 : 1.0;
    DestinationControlVm? receipt;
    final result = _sendDestinationControl(
      row,
      next,
      guard: [row],
      onApplied: (applied) => receipt = applied,
    );
    _syncControlNotes();
    unawaited(
      result.then((error) {
        final wanted = _soloWanted.remove(row.target);
        if (_presetDisposed ||
            owner != (_clientId, engine.session, engine.syncEpoch)) {
          return;
        }
        final applied = receipt;
        if (error != null || applied == null) {
          _reportControlNotice(error ?? 'The mixer did not confirm that solo.');
        } else if (row.surface == 'solo_clear') {
          _ownedManualSolos.clear();
          _ownedSolo = null;
        } else {
          for (final key in _manualTargets(row)) {
            if (next == 1) {
              _ownedManualSolos[key] = applied;
            } else {
              _ownedManualSolos.remove(key);
            }
          }
          if (wanted != null && wanted != next) {
            final now = engine.destinationControls
                .where((r) => r.surface == row.surface && r.sameSetting(row))
                .singleOrNull;
            if (now != null &&
                _manualReady(now) &&
                (now.value == 0 || _ownsManualSolo(now))) {
              _applyManualSolo(now);
            } else {
              _reportControlNotice('Solo was changed elsewhere.');
            }
          }
        }
        _soloStateChanged();
      }),
    );
  }
}
