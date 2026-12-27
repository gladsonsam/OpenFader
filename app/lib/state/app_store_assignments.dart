part of 'app_store.dart';

// Captured-channel membership edits. No selection-dependent setters or timers.
abstract interface class _AppStoreAssignmentsContract {
  String _assignmentLabel(String id);
  String? get _dcaWord;
  bool _groupOpen(String strip, String family, int group);
  void _pollAssignmentEdit(double now);
  void _receiveAssignmentEvent(Map<String, dynamic> event);
  void _interruptAssignmentEdit(String error);
}

mixin _AppStoreAssignments on _AppStoreContext {
  _ChannelAssignmentEdit? _assignmentEdit;
  static final _membership = RegExp(r'^dca([1-9][0-9]*)_assign$');
  static final _group = RegExp(r'^(subgroup|mute_group):([0-9]+)$');

  @override
  String _assignmentLabel(String id) {
    if (_group.firstMatch(id) case final group?) {
      final number = int.parse(group[2]!);
      if (group[1] == 'subgroup') return 'Subgroup ${number + 1}';
      final label = engine.muteGroupLabel(number);
      return int.tryParse(label) == null ? label : 'Mute group $label';
    }
    if (id == 'lr_assign') return _mainMixName(_primaryMainTarget);
    if (parameterAssignsTo(engine.parameterMetadata[id]) case final key?) {
      final strip = engine.strips.where((s) => s.key == key).firstOrNull;
      final name = strip == null ? '' : engine.givenName(strip);
      if (name.isNotEmpty) return name;
      final label = engine.topology
          .where((family) => family['key'] == key)
          .firstOrNull?['label'];
      return label is String && label.isNotEmpty ? label : 'Other main';
    }
    final member = _membership.firstMatch(id)!;
    if (_dcaWord case final word?) return '$word ${member[1]}';
    final label = engine.parameterMetadata[id]?['label'] as String?;
    final identity = 'Control group ${member[1]}';
    return label == null || label == id ? identity : '$identity, $label';
  }

  /// What the DCAs are called here, such as VCA. Null where the mixer has no
  /// word for them.
  @override
  String? get _dcaWord {
    final prefix = engine.topology
        .where((family) => family['kind'] == 'dca')
        .map((family) => family['name_prefix'])
        .whereType<String>()
        .firstOrNull;
    return prefix == null || prefix.isEmpty ? null : prefix;
  }

  /// The number of a DCA, or the name someone gave it.
  String _dcaShort(int number) {
    var left = number - 1;
    for (final family in engine.topology.where((f) => f['kind'] == 'dca')) {
      final count = (family['count'] as num).toInt();
      if (left >= count) {
        left -= count;
        continue;
      }
      final ch = (family['first'] as num).toInt() + left;
      final strip = engine.strips.where((s) => s.ch == ch).firstOrNull;
      if (strip == null) break;
      final name = engine.givenName(strip);
      return name.isEmpty ||
              int.tryParse(name) == number ||
              sameStripName(name, 'DCA $number')
          ? '$number'
          : name;
    }
    return '$number';
  }

  bool _assignmentParamApplies(ChannelNameTarget target, String id) {
    final metadata = engine.parameterMetadata[id];
    final family = _presetFamily(target.channel);
    final tags = family?['params_scope'];
    final kinds = tags is List ? tags : [family?['kind']];
    final scopes = metadata?['scopes'];
    final presentation = parameterPresentation(metadata, (field) {
      final value = engine.params[target.channel]?[field];
      return value is num ? value.toDouble() : null;
    });
    return engine.supportedParams.contains(id) &&
        metadata?['kind'] == 'bool' &&
        scopes is List &&
        scopes.any(kinds.contains) &&
        presentation?['hidden'] != true &&
        presentation?['available'] != false;
  }

  @override
  List<ChannelAssignmentChoice> assignmentsForChannel(
    ChannelNameTarget target, {
    bool includeUnknown = false,
  }) {
    if (!engine.capsReady) return const [];
    bool offered(String id) =>
        _assignmentParamApplies(target, id) &&
        (includeUnknown ||
            _accessParamAllowed(target.channel, id) &&
                assignmentForChannel(target, id) != null);
    final dcas = [
      for (final id in engine.supportedParams)
        if (_membership.firstMatch(id) case final match?)
          (int.parse(match[1]!), id),
    ]..sort((a, b) => a.$1.compareTo(b.$1));
    return [
      for (final (number, id) in dcas)
        if (offered(id))
          ChannelAssignmentChoice(
            id,
            _assignmentLabel(id),
            kind: _dcaWord ?? 'DCA',
            short: _dcaShort(number),
          ),
      // Group capability counts alone do not imply this strip is assignable:
      // require its membership snapshot, including false, from the backend.
      for (var g = 0; g < engine.muteGroupCount; g++)
        if (engine.muteGroupAssign.containsKey('${target.channel}:$g') &&
            (includeUnknown || _groupOpen(target.key, 'mgroup', g)))
          ChannelAssignmentChoice(
            'mute_group:$g',
            _assignmentLabel('mute_group:$g'),
            kind: 'Mute groups',
            short: engine.muteGroupLabel(g),
          ),
      if (engine.supportedParams.contains('lr_assign') && offered('lr_assign'))
        ChannelAssignmentChoice(
          'lr_assign',
          _assignmentLabel('lr_assign'),
          kind: 'Outputs',
          short: _assignmentLabel('lr_assign'),
        ),
      for (final id in engine.supportedParams)
        if (parameterAssignsTo(engine.parameterMetadata[id]) case final key?
            when engine.strips.any((s) => s.key == key) && offered(id))
          ChannelAssignmentChoice(
            id,
            _assignmentLabel(id),
            kind: 'Outputs',
            short: _assignmentLabel(id),
            otherMain: true,
          ),
      for (var g = 0; g < engine.subgroupCount; g++)
        if (engine.subgroupAssign.containsKey('${target.channel}:$g') &&
            (includeUnknown || _groupOpen(target.key, 'subgroup', g)))
          ChannelAssignmentChoice(
            'subgroup:$g',
            'Subgroup ${g + 1}',
            kind: 'Outputs',
            short: 'Subgroup ${g + 1}',
          ),
    ];
  }

  @override
  bool? assignmentForChannel(ChannelNameTarget target, String id) {
    final group = _group.firstMatch(id);
    if (group != null) {
      final values = group[1] == 'subgroup'
          ? engine.subgroupAssign
          : engine.muteGroupAssign;
      if (group[1] == 'subgroup') {
        final context = _captureOutputEdit(
          'subgroup/${(int.parse(group[2]!) + 1).toString().padLeft(2, '0')}',
          'assignment',
        );
        if (context == null) return null;
        final canonical = int.parse(context.target.split('/').last) - 1;
        return values['${target.channel}:$canonical'];
      }
      return values['${target.channel}:${group[2]}'];
    }
    if (!engine.valueKnown(target.channel, id)) return null;
    final value = engine.params[target.channel]?[id];
    return value is bool ? value : null;
  }

  @override
  bool _groupOpen(String strip, String family, int group) =>
      engine.clientPolicy?.allowMain != false &&
      accessTargetAllowed(strip) &&
      accessTargetAllowed('$family/${'${group + 1}'.padLeft(2, '0')}');

  String? _assignmentUnavailable(ChannelNameTarget target, String id,
      {bool settling = false}) {
    if (target.accessEpoch != controlAccessEpoch) {
      return 'The access limits changed. Open this again.';
    }
    if (!engine.connected ||
        engine.session != target.session ||
        !engine.strips.any(
          (s) => s.ch == target.channel && s.key == target.key,
        )) {
      return 'Connection or channel changed. Reopen Assign.';
    }
    if (!assignmentsForChannel(target).any((c) => c.id == id) ||
        assignmentForChannel(target, id) == null) {
      return 'This assignment is unavailable on this channel.';
    }
    final group = _group.firstMatch(id);
    if (group != null) {
      final family = group[1] == 'subgroup' ? 'subgroup' : 'mgroup';
      if (!_groupOpen(target.key, family, int.parse(group[2]!))) {
        return 'Group access limited';
      }
    }
    final fields = _linkedEditFields(id);
    if (fields != null) {
      return _linkedEdit(target.channel, id, fields, settling: settling) == null
          ? 'Check strip access and link state.'
          : null;
    }
    // Protect the sibling while linked or link state is unknown/pending.
    // Do not expand the write: the backend owns each provider's link policy.
    final partner = linkPartnerForChannel(target);
    final members = [
      target.channel,
      if (partner != null &&
          (linkedForChannel(target) != false ||
              engine.params[partner]?['link'] != false ||
              _presetVerifiedFields[target.channel]?.contains('link') != true ||
              _presetVerifiedFields[partner]?.contains('link') != true ||
              _maps.pending.containsKey(
                ps.pendingKey(target.channel, 'link'),
              ) ||
              _maps.pending.containsKey(ps.pendingKey(partner, 'link'))))
        partner,
    ];
    for (final ch in members) {
      if (group != null) {
        final key = engine.strips.where((s) => s.ch == ch).singleOrNull?.key;
        if (key == null || !accessTargetAllowed(key)) {
          return 'Group access limited';
        }
      }
      if (!_accessParamAllowed(ch, id)) {
        return 'This assignment is limited on this device.';
      }
      if (engine.locks.containsKey(ch)) {
        return 'This channel or its linked one is locked by another device.';
      }
      if (_maps.pending.containsKey(ps.pendingKey(ch, 'link')) ||
          _presetEditingBlocked(ch, id) ||
          _maps.pending.containsKey(ps.pendingKey(ch, id))) {
        return 'The last change is still on its way.';
      }
    }
    return null;
  }

  @override
  String? assignmentEditError(ChannelNameTarget target, String id) =>
      _assignmentUnavailable(target, id) ??
      (_assignmentEdit == null ? null : 'The last change is still on its way.');

  @override
  Future<ChannelAssignmentResult> assignChannel(
    ChannelNameTarget target,
    String id,
    bool value, {
    required bool expected,
  }) {
    final error = assignmentEditError(target, id);
    if (error != null) return Future.value(ChannelAssignmentResult(error));
    if (assignmentForChannel(target, id) != expected || value == expected) {
      return Future.value(
        const ChannelAssignmentResult(
          'This was changed on the mixer. Check it, then try again.',
        ),
      );
    }
    final group = _group.firstMatch(id);
    final relationship = group != null && group[1] == 'subgroup'
        ? _captureOutputEdit(
            'subgroup/${(int.parse(group[2]!) + 1).toString().padLeft(2, '0')}',
            'assignment',
          )
        : _paramOutputContext(target.channel, id);
    if (group != null && group[1] == 'subgroup' && relationship == null) {
      return Future.value(
        const ChannelAssignmentResult('This assignment is unavailable.'),
      );
    }
    final fields = _linkedEditFields(id);
    final guard =
        fields == null ? null : _linkedEdit(target.channel, id, fields);
    if (fields != null && (guard == null || guard.observed != expected)) {
      return Future.value(const ChannelAssignmentResult(
          'This was changed on the mixer. Check it, then try again.'));
    }
    final command = group == null
        ? {
            'cmd': guard == null ? 'param' : 'param_guarded',
            if (guard != null) 'expect': guard.expected,
            'ch': target.channel,
            'key': target.key,
            'field': id,
            'value': value,
          }
        : {
            'cmd': '${group[1]}_assign',
            'ch': target.channel,
            'key': target.key,
            'group': relationship == null
                ? int.parse(group[2]!)
                : int.parse(relationship.target.split('/').last) - 1,
            'member': value,
          };
    final witness = relationship?.relationship;
    if (witness != null) {
      command['output_relationship'] = Cmds.outputRelationship(witness);
    }
    final edit = _ChannelAssignmentEdit(
      target,
      id,
      value,
      _nowMs() + ps.confirmTimeoutMs,
    );
    _assignmentEdit = edit;
    notifyListeners();
    // Listeners may navigate, reconnect or change local permissions during
    // notification. Revalidate before dispatch; an interrupted edit stays dead.
    if (!identical(_assignmentEdit, edit)) return edit.done.future;
    final dispatchError =
        (relationship != null && !_outputEditCurrent(relationship)
            ? 'The mixer changed. Open this again.'
            : null) ??
        _assignmentUnavailable(target, id) ??
        (assignmentForChannel(target, id) != expected ||
                guard?.identity != channelEditContext(target, id)
            ? 'This was changed on the mixer. Check it, then try again.'
            : null);
    if (dispatchError != null) {
      _interruptAssignmentEdit(dispatchError);
      return edit.done.future;
    }
    // Immediate dispatch, with no coalescer or selection lookup after an await.
    unawaited(
      Future<void>.sync(() => _command(_clientId, jsonEncode(command))).then(
        (_) {
          if (!identical(_assignmentEdit, edit)) return;
          edit.sent = true;
          _pollAssignmentEdit(_nowMs());
          if (identical(_assignmentEdit, edit) && edit.observed) {
            _finishAssignmentEdit(null);
          }
        },
        onError: (Object error) {
          if (identical(_assignmentEdit, edit)) {
            _interruptAssignmentEdit(
              failed('Could not send the assignment.', error),
            );
          }
        },
      ),
    );
    return edit.done.future;
  }

  @override
  void _interruptAssignmentEdit(String error) => _finishAssignmentEdit(error);

  void _finishAssignmentEdit(String? error) {
    final edit = _assignmentEdit;
    _assignmentEdit = null;
    if (edit == null) return;
    edit.done.complete(
      ChannelAssignmentResult(error, verified: edit.verified),
    );
    notifyListeners();
  }

  @override
  void _pollAssignmentEdit(double now) {
    final edit = _assignmentEdit;
    if (edit == null) return;
    final error = _assignmentUnavailable(edit.target, edit.id, settling: true);
    if (error != null || now >= edit.deadline) {
      _interruptAssignmentEdit(
        error ??
            'The mixer did not confirm that change. Check the mixer.',
      );
    }
  }

  @override
  void _receiveAssignmentEvent(Map<String, dynamic> event) {
    _pollAssignmentEdit(_nowMs());
    final edit = _assignmentEdit;
    if (edit == null) return;
    final ch = event['ch'];
    if (event['type'] == 'error' && (ch == null || ch == edit.target.channel)) {
      _interruptAssignmentEdit(
        '${plainError(event['message'])} '
        'The assignment may have changed. Check the mixer.',
      );
      return;
    }
    if (ch != edit.target.channel ||
        (event['key'] != null && event['key'] != edit.target.key)) {
      return;
    }
    final group = _group.firstMatch(edit.id);
    final writer = engine.clientId.isEmpty ? _clientId : engine.clientId;
    final matches = group == null
        ? event['type'] == 'param' &&
            event['field'] == edit.id &&
            event['value'] == edit.value &&
            (_linkedEditFields(edit.id) != null
                ? event['by'] == writer && event['authority'] == 'verified'
                : (event['by'] == null || event['by'] == writer) &&
                    (event['authority'] == 'accepted' ||
                        event['authority'] == 'verified'))
        : event['type'] == '${group[1]}_assign' &&
              event['group'] ==
                  (_canonicalOutput(
                            'subgroup/${(int.parse(group[2]!) + 1).toString().padLeft(2, '0')}',
                            'assignment',
                          ) is String &&
                          group[1] == 'subgroup'
                      ? int.parse(
                              _canonicalOutput(
                                'subgroup/${(int.parse(group[2]!) + 1).toString().padLeft(2, '0')}',
                                'assignment',
                              )!.split('/').last,
                            ) -
                            1
                      : int.parse(group[2]!)) &&
              event['member'] == edit.value;
    if (matches) {
      // Events have no request ID: even own-writer verified state can be an
      // earlier ABA edit. Report observation only; let dispatch errors win.
      edit.observed = true;
      edit.verified = event['authority'] == 'verified';
      if (edit.sent) _finishAssignmentEdit(null);
    }
  }
}

class _ChannelAssignmentEdit {
  final ChannelNameTarget target;
  final String id;
  final bool value;
  final double deadline;
  bool sent = false, observed = false, verified = false;
  final done = Completer<ChannelAssignmentResult>();
  _ChannelAssignmentEdit(this.target, this.id, this.value, this.deadline);
}
