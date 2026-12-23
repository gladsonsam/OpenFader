part of 'app_store.dart';

// Stable solo destinations supplement real topology strips. No synthetic ch IDs.
extension _SoloControls on _AppStoreContext {
  DestinationControlVm? _exclusiveSoloRow(int ch) {
    final key = engine.strips.where((s) => s.ch == ch).singleOrNull?.key;
    if (key == null) return null;
    return engine.destinationControls
        .where((row) => row.target == key && row.exclusiveSolo)
        .singleOrNull;
  }

  bool _exclusiveSoloReady(DestinationControlVm row) {
    if (!exclusiveSoloEnabled ||
        _soloChangePending ||
        !row.exclusiveSolo ||
        !destinationControlIsCurrent(row)) {
      return false;
    }
    for (final key in row.members) {
      final strip = engine.strips.where((s) => s.key == key).singleOrNull;
      if (strip == null ||
          !_accessParamAllowed(strip.ch, 'solo')) {
        return false;
      }
      final lock = engine.locks[strip.ch];
      if (lock != null && lock != engine.clientId) return false;
      final pair = engine.stereoPairs.where((p) => p.contains(strip.ch));
      if (pair.length > 1 ||
          pair.any((p) => p.any((ch) =>
              !engine.valueCurrent(ch, 'link') ||
              engine.params[ch]?['link'] != false ||
              ps.isPending(_maps, ch, 'link')))) {
        return false;
      }
    }
    // The engine broadcasts one bank to every observer. A verified bit is
    // only ours when it still matches this client's activation receipt.
    if (row.value == 1 || row.members.length > 1) {
      final held = _ownedSolo;
      if (held == null ||
          !row.members.contains(held.target) ||
          (row.value == 1) != (held.target == row.target) ||
          row.revision != held.revision ||
          row.generation != held.generation ||
          !engine.destinationControls.contains(held)) {
        return false;
      }
    }
    return true;
  }

  void _toggleExclusiveSolo(int ch) {
    final row = _exclusiveSoloRow(ch);
    if (row == null || !_exclusiveSoloReady(row)) return;
    final owner = (_clientId, engine.session, engine.syncEpoch);
    final next = row.value == 1 ? 0.0 : 1.0;
    final result = setDestinationControlWithReceipt(row, next);
    _syncControlNotes();
    unawaited(result.then((receipt) {
      final wanted = _soloWanted.remove(row.target);
      if (_presetDisposed ||
          owner != (_clientId, engine.session, engine.syncEpoch)) {
        return;
      }
      if (receipt.error != null) {
        _reportControlNotice(receipt.error!);
      } else {
        _ownedSolo = next == 1 ? receipt.applied : null;
        if (wanted != null && wanted != next) _toggleExclusiveSolo(ch);
      }
      _soloStateChanged();
    }));
  }

  bool get _hasAnySolo => _hardSoloCount > 0;
  int get _hardSoloCount => _guardedSolo
      ? engine.strips.where((s) {
          final row = _manualSoloRow(s.ch);
          return row?.authority == 'verified'
              ? row?.value == 1
              : engine.solos.contains(s.ch);
        }).length
      : engine.solos
          .where((ch) =>
              _targetSolo(ch) == null && _inputSoloDescriptor(ch) == null)
          .length +
      _targetSoloRows.where((r) => r.value == 1).length;

  List<DestinationControlVm> get _targetSoloRows => engine.destinationControls
      .where((r) => r.surface == 'solo')
      .toList(growable: false);

  bool _inputSoloStrip(int ch) => engine.topology.any((f) =>
      f['kind'] == 'in' && ch >= (f['first'] as num).toInt() &&
      ch < (f['first'] as num).toInt() + (f['count'] as num).toInt());

  DestinationControlVm? _inputSoloDescriptor(int ch) {
    if (!_inputSoloStrip(ch)) return null;
    final key = engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
    return _targetSoloRows
        .where((r) => r.target == key)
        .firstOrNull;
  }

  DestinationControlVm? _targetSolo(int ch) {
    var target = ch < 0
        ? masterProcessingTarget
        : engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
    if (ch >= 0 && _inputSoloStrip(ch)) return null;
    var id = 'solo';
    if (target?.startsWith('ret/') == true) {
      target = target!.replaceFirst('ret/', 'return/');
    }
    if (target?.startsWith('mix/') == true) {
      target = target!.replaceFirst('mix/', 'bus/');
    }
    if (ch < 0 && _busId.startsWith('solo:')) {
      final parts = _busId.split(':');
      target = parts[1];
      id = parts[2];
    } else if (target?.startsWith('fxsnd/') == true) {
      target = target!.replaceFirst('fxsnd/', 'fx/');
      id = 'send_solo';
    } else if (target?.startsWith('fxret/') == true) {
      target = target!.replaceFirst('fxret/', 'fx/');
      id = 'return_solo';
    } else if (target?.startsWith('dca/') == true) {
      target = target!.replaceFirst('dca/', 'vca/');
    }
    return _targetSoloRows
        .where((r) => r.target == target && r.id == id)
        .firstOrNull;
  }

  bool _targetSoloReady(int ch) {
    final row = _targetSolo(ch);
    return row != null &&
        destinationControlIsCurrent(row) &&
        accessFamilyAllowed(AccessFamily.channelSolo) &&
        engine.locks.isEmpty;
  }

  bool _hardSoloValue(int ch) => _targetSolo(ch)?.value == 1;

  bool get _advertisedSoloClearReady =>
      engine.connected &&
      engine.capsReady &&
      _online &&
      !locked &&
      engine.locks.isEmpty &&
      _targetSoloRows.isNotEmpty &&
      _targetSoloRows.every(
        (r) =>
            r.authority == 'verified' &&
            r.available &&
            _accessDestinationAllowed(r),
      );

  List<MixerBusRow> get _soloBusRows {
    final rows = _targetSoloRows;
    if (rows.isEmpty) return const [];
    // Looked up once per strip, not once per strip for every row.
    final onStrips = {for (final s in engine.strips) ?_targetSolo(s.ch)};
    final inputs = {
      for (final s in engine.strips)
        if (_inputSoloStrip(s.ch)) s.key,
    };
    return [
      for (final row in rows.where((r) =>
          !onStrips.contains(r) &&
          !inputs.contains(r.target) &&
          !r.target.startsWith('bus/') &&
          !r.target.startsWith('subgroup/')))
        MixerBusRow(
            id: 'solo:${row.target}:${row.id}',
            name: row.targetLabel,
            sub: 'Solo',
            muted: false,
            active: _busId == 'solo:${row.target}:${row.id}',
            meter: _busMeters.putIfAbsent(
                'solo:${row.target}:${row.id}', () => ValueNotifier(double.nan))),
    ];
  }

  void _writeTargetSolo(int ch) {
    final row = _targetSolo(ch);
    if (row == null || !_targetSoloReady(ch)) return;
    // Guarded immediate command, never coalesced or replayed after reconnect.
    unawaited(
      setDestinationControl(row, _destinationAwaited(row) == 1 ? 0 : 1).then((
        error,
      ) {
        if (error != null) _noteTransportError(StateError(error));
      }),
    );
  }
}
