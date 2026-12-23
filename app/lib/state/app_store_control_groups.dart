part of 'app_store.dart';

// Group mutes are independent observations. They must never change what the
// local Mute button toggles, even when several groups overlap.
extension _ControlGroupInfluence on _AppStoreContext {
  MixerGroupNote _controlGroupInfluence(int channel) {
    const empty = (detail: '', mutedBy: null);
    if (!engine.connected) return empty;
    final target = channel < 0 ? masterProcessingTarget : null;
    final member = engine.strips
        .where((s) => target == null ? s.ch == channel : s.key == target)
        .firstOrNull;
    if (member == null || !accessTargetAllowed(member.key)) return empty;

    final causes = engine.groupMutesOf(member.ch);
    final heldBy = <String>[
      for (final group in causes?.groups ?? const <int>[])
        if (group < engine.muteGroupCount) engine.muteGroupLabel(group),
    ];
    final policy = mixerProviderPolicy(engine.driver);
    final toDb = lawForDriver(policy.controlGroupLaw ?? engine.driver)?.toDb;
    final labels = <String>[];
    var complete = toDb != null && engine.valueKnown(member.ch, 'fader');
    var effective = toDb?.call(_stripFaderValue(member.ch, member.fader));
    var group = 1;
    for (final family in engine.topology.where((f) => f['kind'] == 'dca')) {
      final first = (family['first'] as num).toInt();
      final count = (family['count'] as num).toInt();
      for (var n = 0; n < count; n++, group++) {
        final index = first + n;
        final field = 'dca${group}_assign';
        final holding = causes?.dcas.contains(index) == true;
        if (!holding && !_stripParamApplies(member.ch, field)) continue;
        final known = engine.valueKnown(member.ch, field);
        if (!known) complete = false;
        if (!holding && (!known || engine.params[member.ch]?[field] != true)) {
          continue;
        }

        final master = engine.strips.where((s) => s.ch == index).firstOrNull;
        final visible = master != null && accessTargetAllowed(master.key);
        final name = visible && master.name.trim().isNotEmpty
            ? master.name
            : '${family['name_prefix'] ?? 'Group'} ${n + 1}';
        if (holding) heldBy.add(name);
        if (!visible) {
          complete = false;
          continue;
        }
        final db = engine.valueKnown(index, 'fader')
            ? toDb?.call(_stripFaderValue(index, master.fader))
            : null;
        if (db == null) {
          complete = false;
        } else if (effective != null) {
          effective += db;
        }
        if (policy.additiveControlGroups) {
          final muted =
              engine.valueKnown(index, 'mute') &&
              _stripMuteValue(index, master.muted);
          labels.add(muted ? '$name (muted)' : name);
        } else {
          labels.add('$name ${_groupLevel(db)} dB');
        }
      }
    }
    final mutedBy = heldBy.isEmpty ? null : 'Muted by ${heldBy.join(', ')}';
    final detail = [
      if (labels.isNotEmpty) labels.join(' · '),
      if (labels.isNotEmpty && policy.additiveControlGroups)
        'Effective ${_groupLevel(complete ? effective : null)} dB',
      ?mutedBy,
    ].join(' · ');
    return (detail: detail, mutedBy: mutedBy);
  }

  String _groupLevel(double? db) => db == null
      ? '—'
      : db.isFinite
      ? (db.abs() < .05 ? 0.0 : db).toStringAsFixed(1)
      : '−∞';
}

// A button captures the switch, affected strips and session it displayed.
// Reconfirming after a peer edit must never toggle the new selection.
extension _MuteGroupControls on _AppStoreContext {
  MixerMuteGroup _muteGroup(int index) {
    final target = 'mgroup/${(index + 1).toString().padLeft(2, '0')}';
    final label = engine.muteGroupLabel(index);
    final session = (
      _clientId,
      engine.session,
      engine.syncEpoch,
      controlAccessEpoch,
    );
    final rows = engine.destinationControls.where(
      (r) => r.surface == 'mute_group',
    );
    final direct =
        rows.isEmpty &&
        mixerProviderPolicy(engine.driver).directMuteGroupSwitches;
    final row = rows.where((r) => r.target == target).singleOrNull;
    final muted = direct
        ? engine.muteGroups[index]
        : row != null &&
              row.guardedMuteGroup &&
              row.authority == 'verified' &&
              (row.value == 0 || row.value == 1)
        ? row.value == 1
        : null;
    MixerMuteGroup unavailable(String reason) =>
        (muted: muted, reason: reason, toggle: null, review: null);
    if (index < 0 ||
        index >= engine.muteGroupCount ||
        muted == null ||
        !engine.capsReady ||
        !_online ||
        !engine.connected) {
      return unavailable('Group unavailable');
    }
    if (locked ||
        engine.clientPolicy?.allowMain == false ||
        !accessTargetAllowed(target) ||
        (!direct && (row == null || !destinationControlIsCurrent(row)))) {
      return unavailable('Group or member locked');
    }

    final review = muted && row?.id == 'member_mute' && row!.members.isNotEmpty;
    String detail() {
      if (!review) return '';
      final names = row.members.map((key) {
        final strip = engine.strips.where((s) => s.key == key).singleOrNull;
        final name = strip?.name.trim() ?? '';
        return name.isEmpty ? key : '$key · $name';
      });
      return '${row.description}\n\n${names.join('\n')}';
    }

    final scope = detail();
    void apply() {
      // This group is switching already.
      if (_presetDisposed ||
          _destinationHasPending(target) ||
          row != null && _destinationAwaited(row) != row.value) {
        return;
      }
      if (session !=
              (
                _clientId,
                engine.session,
                engine.syncEpoch,
                controlAccessEpoch,
              ) ||
          !_online ||
          !engine.connected ||
          !engine.capsReady ||
          locked ||
          engine.clientPolicy?.allowMain == false ||
          !accessTargetAllowed(target) ||
          label != engine.muteGroupLabel(index) ||
          (direct
              ? engine.muteGroups[index] != muted ||
                    engine.destinationControls.any(
                      (r) => r.surface == 'mute_group',
                    )
              : row == null ||
                    !destinationControlIsCurrent(row) ||
                    detail() != scope)) {
        _reportControlNotice('That group was changed elsewhere. Nothing was sent.');
        return;
      }
      if (direct) {
        _send(Cmds.muteGroup(index, !muted));
        return;
      }
      if (row == null) return;
      DestinationControlVm? receipt;
      unawaited(
        _sendInTurn(
          row,
          muted ? 0 : 1,
          wide: true,
          onApplied: (r) => receipt = r,
        ).then((error) {
          if (_presetDisposed ||
              session !=
                  (
                    _clientId,
                    engine.session,
                    engine.syncEpoch,
                    controlAccessEpoch,
                  )) {
            return;
          }
          if (error != null || receipt == null) {
            _reportControlNotice(
              error ?? 'The mixer did not confirm that group.',
            );
          }
        }),
      );
    }

    return (
      muted: muted,
      reason: null,
      toggle: review ? null : apply,
      review: review
          ? (
              title: 'Release $label?',
              detail: scope,
              action: 'Release',
              confirm: apply,
            )
          : null,
    );
  }
}
