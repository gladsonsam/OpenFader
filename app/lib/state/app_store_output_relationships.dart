part of 'app_store.dart';

/// A gesture/editor captures authority before yielding or entering a queue.
class _OutputEditContext {
  const _OutputEditContext(
    this.session,
    this.target,
    this.family,
    this.relationship,
  );
  final int session;
  final String target;
  final String family;
  final OutputRelationship? relationship;
}

abstract interface class _AppStoreOutputRelationshipsContract {
  OutputRelationship? _outputRelationship(String target);
  String? _canonicalOutput(String target, String family);
  bool _outputScopesOverlap(String a, String b);
  _OutputEditContext? _captureOutputEdit(String target, String family);
  bool _outputOpen(String target, String family);
  bool _outputEditCurrent(_OutputEditContext context);
  String? _destinationOutputFamily(DestinationControlVm control);
  _OutputEditContext? _paramOutputContext(int ch, String field);
  String? _paramOutputTarget(int ch, String field);
  String _paramOutputFamily(String field);
  String? _canonicalSendField(String field, _OutputEditContext context);
  int? _canonicalParamChannel(int ch, String field);
  bool _outputCommandAllowed(Map command);
}

mixin _AppStoreOutputRelationships on _AppStoreContext {
  static final _subAssignmentField = RegExp(r'^sub([1-9]\d*)$');
  static final _sendField = RegExp(r'^send([1-9]\d*)_');

  @override
  OutputRelationship? _outputRelationship(String target) => engine
      .outputRelationships
      .where((row) => row.members.contains(target))
      .firstOrNull;

  @override
  String? _canonicalOutput(String target, String family) {
    if (!engine.outputRelationshipsValid) return null;
    final row = _outputRelationship(target);
    return row == null ? target : row.canonicalTarget(target, family);
  }

  /// [target] and what moves with it.
  Set<String> _outputScope(String target) {
    final row = _outputRelationship(target);
    return row == null || row.state == OutputRelationshipState.unlinked
        ? {target}
        : row.members.toSet();
  }

  @override
  bool _outputScopesOverlap(String a, String b) =>
      (_outputRelationship(a)?.members.toSet() ?? {a})
          .intersection(_outputRelationship(b)?.members.toSet() ?? {b})
          .isNotEmpty;

  /// Whether this device may change [family] of [target], also while its link
  /// is not known.
  @override
  bool _outputOpen(String target, String family) {
    final permission = switch (family) {
      'processing' => AccessFamily.masterDsp,
      'pan' => AccessFamily.pan,
      'identity' => AccessFamily.channelId,
      _ => null,
    };
    return (permission == null || accessFamilyAllowed(permission)) &&
        _outputScope(target).every(accessTargetAllowed);
  }

  @override
  _OutputEditContext? _captureOutputEdit(String target, String family) {
    final canonical = _canonicalOutput(target, family);
    if (canonical == null || !_outputOpen(target, family)) return null;
    return _OutputEditContext(
      engine.session,
      canonical,
      family,
      _outputRelationship(target),
    );
  }

  @override
  bool _outputEditCurrent(_OutputEditContext context) =>
      engine.session == context.session &&
      engine.outputRelationshipsValid &&
      _outputRelationship(context.target) == context.relationship &&
      _canonicalOutput(context.target, context.family) == context.target &&
      _outputScope(context.target).every(accessTargetAllowed);

  @override
  String? _destinationOutputFamily(DestinationControlVm control) =>
      control.surface == 'output_link'
      ? 'link'
      : control.surface.startsWith('output_')
      ? 'processing'
      : control.sendSlot != null
      ? 'tap'
      : null;

  @override
  String? _paramOutputTarget(int ch, String field) {
    final assignment = _subAssignmentField.firstMatch(field);
    if (assignment != null) {
      return 'subgroup/${int.parse(assignment[1]!).toString().padLeft(2, '0')}';
    }
    final send = _sendField.firstMatch(field);
    if (send != null) {
      final slot = int.parse(send[1]!);
      final presentation = parameterPresentation(
        engine.parameterMetadata['send${slot}_level'],
        (_) => null,
      );
      final destination = presentation?['destination'];
      if (destination is Map && destination['key'] is String) {
        return destination['key'] as String;
      }
      return engine.destinationControls
          .where((c) => c.sendSlot == slot)
          .firstOrNull
          ?.target;
    }
    final kind = engine.topology
        .where(
          (f) =>
              f['first'] is num &&
              f['count'] is num &&
              ch >= (f['first'] as num) &&
              ch < (f['first'] as num) + (f['count'] as num),
        )
        .firstOrNull?['kind'];
    // Inputs/returns have no output relationship. Resolve the family first so
    // each input fader sample avoids a redundant full strip lookup (this
    // helper is also called by canonicalization and command validation).
    if (!const [
      'bus',
      'subgroup',
      'main',
      'mtx',
      'fxsnd',
      'dca',
    ].contains(kind)) {
      return null;
    }
    return engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
  }

  @override
  String _paramOutputFamily(String field) => field.startsWith('send')
      ? (field.endsWith('_tap') ? 'tap' : 'send')
      : const ['fader', 'mute'].contains(field)
      ? 'master'
      : const ['name', 'color', 'icon'].contains(field)
      ? 'identity'
      : field == 'pan'
      ? 'pan'
      : field.endsWith('_assign') || RegExp(r'^sub[1-9]\d*$').hasMatch(field)
      ? 'assignment'
      : 'processing';

  @override
  _OutputEditContext? _paramOutputContext(int ch, String field) {
    final target = _paramOutputTarget(ch, field);
    return target == null
        ? null
        : _captureOutputEdit(target, _paramOutputFamily(field));
  }

  @override
  String? _canonicalSendField(String field, _OutputEditContext context) {
    if (RegExp(r'^sub[1-9]\d*$').hasMatch(field)) {
      final canonical = 'sub${int.parse(context.target.split('/').last)}';
      return engine.supportedParams.contains(canonical) ? canonical : null;
    }
    final match = RegExp(r'^send([1-9]\d*)_(.+)$').firstMatch(field);
    if (match == null) return field;
    for (final candidate in engine.supportedParams) {
      if (!RegExp(r'^send[1-9]\d*_' + RegExp.escape(match[2]!) + r'$')
          .hasMatch(candidate)) {
        continue;
      }
      if (_paramOutputTarget(-1, candidate) == context.target) return candidate;
    }
    return null;
  }

  @override
  int? _canonicalParamChannel(int ch, String field) {
    final target = _paramOutputTarget(ch, field);
    if (target == null) {
      return field.startsWith('send') &&
          (!engine.outputRelationshipsValid || engine.outputRelationships.isNotEmpty) ? null : ch;
    }
    final context = _captureOutputEdit(target, _paramOutputFamily(field));
    if (context == null) return null;
    if (field.startsWith('send') || RegExp(r'^sub[1-9]\d*$').hasMatch(field)) {
      return ch;
    }
    return engine.strips.where((s) => s.key == context.target).firstOrNull?.ch;
  }

  @override
  bool _outputCommandAllowed(Map command) {
    final cmd = command['cmd'];
    String? target;
    var family = 'master';
    if (const ['bus_fader', 'bus_mute'].contains(cmd) &&
        command['bus'] is int) {
      target =
          'bus/${((command['bus'] as int) + 1).toString().padLeft(2, '0')}';
    } else if (const [
          'subgroup_fader',
          'subgroup_mute',
          'subgroup_assign',
        ].contains(cmd) &&
        command['group'] is int) {
      target =
          'subgroup/${((command['group'] as int) + 1).toString().padLeft(2, '0')}';
      if (cmd == 'subgroup_assign') family = 'assignment';
    } else if (const [
      'main_fader',
      'main_mute',
      'set_main_fader',
    ].contains(cmd)) {
      target = _primaryMainTarget;
    } else if (const [
          'param',
          'param_guarded',
          'fader',
          'mute',
        ].contains(cmd) &&
        command['ch'] is int) {
      final field = cmd == 'param' || cmd == 'param_guarded'
          ? command['field']
          : cmd;
      if (field is! String) return false;
      if (field.startsWith('send') && !engine.outputRelationshipsValid) {
        return false;
      }
      target = _paramOutputTarget(command['ch'] as int, field);
      if (field.startsWith('send') && target == null && engine.outputRelationships.isNotEmpty) return false;
      family = _paramOutputFamily(field);
    } else if (cmd == 'destination_param') {
      final control = engine.destinationControls
          .where(
            (c) => c.target == command['target'] && c.id == command['control'],
          )
          .firstOrNull;
      if (control == null) return false;
      final role = _destinationOutputFamily(control);
      if (role == null) return true;
      if (role == 'link') {
        final relationship = _outputRelationship(control.target);
        return engine.outputRelationshipsValid &&
            relationship != null &&
            relationship.state != OutputRelationshipState.unknown &&
            listEquals(control.members, relationship.members) &&
            control.generation == relationship.generation &&
            control.revision == relationship.revision &&
            control.members.every(accessTargetAllowed);
      }
      target = control.target;
      family = role;
    }
    if (target == null) return true;
    final context = _captureOutputEdit(target, family);
    if (context == null || context.target != target) return false;
    final row = context.relationship;
    return row == null
        ? command['output_relationship'] == null
        : jsonEncode(command['output_relationship']) ==
              jsonEncode(Cmds.outputRelationship(row));
  }
}
