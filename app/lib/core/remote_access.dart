/// Local host administration. IDs here identify an authorized session,
/// never a credential or the engine actor assigned to one of its sockets.
enum RemoteRole {
  readOnly('read_only', 'View only'),
  musician('musician', 'Musician'),
  full('full', 'Full access');

  const RemoteRole(this.wire, this.label);
  final String wire, label;

  static RemoteRole read(Object? value) =>
      values.where((role) => role.wire == value).singleOrNull ??
      (throw const FormatException('Unknown server role'));
}

/// Only the non-secret public ID from sign-in is used for matching.
String remoteClientCode(String id) =>
    id.length < 8 ? id : id.substring(0, 8).toUpperCase();

class RemoteControlTarget {
  const RemoteControlTarget(
    this.key,
    this.label, {
    required this.source,
    required this.mix,
  });
  final String key, label;

  /// An input or return.
  final bool source;

  /// A mix that a musician can have as their own.
  final bool mix;
}

/// Why a musician has no access now.
enum RemoteGrantHold {
  waiting('waiting for mixer'),
  changed('mixer changed'),
  ended('give access again');

  const RemoteGrantHold(this.label);
  final String label;

  static RemoteGrantHold? read(Map row) => row['stale'] != true
      ? null
      : values.where((v) => v.name == row['hold']).firstOrNull ?? ended;
}

class RemoteClientGrant {
  const RemoteClientGrant(
    this.id,
    this.role,
    this.connections,
    this.stripKeys,
    this.hold,
    this.mainFaders,
    this.device,
    this.label,
    this.waiting, {
    this.shared = false,
    this.unkept = false,
    this.seen,
  });
  final String id;
  final RemoteRole role;
  final int connections;
  final Set<String> stripKeys;
  final RemoteGrantHold? hold;

  /// With an older app it comes back as a new device when it signs in again.
  final bool unkept;

  /// May move the selected strips' faders in the main mix.
  final bool mainFaders;

  /// The name of a device that is kept until it is removed. Null for a sign-in
  /// that nobody has decided about, which ends with the host.
  final String? device;

  /// What a sign-in calls itself.
  final String? label;

  /// Whether nobody has decided yet what it may do.
  final bool waiting;

  /// When it was last connected, by the clock of this computer.
  final DateTime? seen;

  /// Whether another one calls itself the same.
  final bool shared;

  /// With the code that the device itself shows, where its name is not enough.
  String get name => switch (device ?? label) {
    null => remoteClientCode(id),
    final name when shared => '$name · ${remoteClientCode(id)}',
    final name => name,
  };
}

class RemoteAccessView {
  const RemoteAccessView._(
    this.revision,
    this.defaultRole,
    this.persistent,
    this.guardsNew,
    this.driver,
    this.epoch,
    this.targets,
    this.clients,
  );
  final int revision, epoch;
  final RemoteRole defaultRole;
  final bool persistent;

  /// Whether a limited client could come back as a new one with more rights,
  /// as there is no password.
  final bool guardsNew;
  final String driver;
  final List<RemoteControlTarget> targets;
  final List<RemoteClientGrant> clients;

  static RemoteAccessView? read(Map<String, dynamic> response) {
    if (!response.containsKey('access')) return null; // Older host.
    Never invalid() => throw const FormatException('Invalid client access');
    final data = response['access'];
    if (data is! Map ||
        data['clients'] is! List ||
        data['revision'] is! int ||
        data['guards_new'] is! bool? ||
        data['persistent'] is! bool) {
      invalid();
    }
    final initial = RemoteRole.read(data['default']);
    final catalogue = data['catalogue'];
    if (initial == RemoteRole.musician ||
        catalogue is! Map ||
        catalogue['epoch'] is! int ||
        catalogue['driver'] is! String ||
        catalogue['targets'] is! List) {
      invalid();
    }
    final targets = <String, RemoteControlTarget>{};
    for (final row in catalogue['targets']) {
      if (row is! Map ||
          row['key'] is! String ||
          row['label'] is! String ||
          !const {'in', 'ret', 'bus', 'fxsnd'}.contains(row['kind']) ||
          targets.containsKey(row['key'])) {
        invalid();
      }
      final source = const {'in', 'ret'}.contains(row['kind']);
      targets[row['key']] = RemoteControlTarget(
        row['key'],
        row['label'],
        source: source,
        mix: row['kind'] == 'bus',
      );
    }
    String? named(Object? row) => row is! Map
        ? null
        : switch (row['device'] ?? row['label']) {
            final String name => name,
            _ => null,
          };
    final names = <String, int>{};
    for (final row in data['clients']) {
      if (named(row) case final name?) names[name] = (names[name] ?? 0) + 1;
    }
    final ids = <String>{};
    final clients = <RemoteClientGrant>[];
    for (final row in data['clients']) {
      if (row is! Map ||
          row['id'] is! String ||
          !ids.add(row['id']) ||
          row['connections'] is! int ||
          row['stale'] is! bool ||
          row['strips'] is! List ||
          row['device'] is! String? ||
          row['main_faders'] is! bool?) {
        invalid();
      }
      final role = RemoteRole.read(row['role']);
      final strips = <String>{};
      for (final key in row['strips']) {
        if (key is! String || !targets.containsKey(key) || !strips.add(key)) {
          invalid();
        }
      }
      if (role == RemoteRole.musician
          ? !strips.any((k) => targets[k]!.source)
          : strips.isNotEmpty) {
        invalid();
      }
      clients.add(
        RemoteClientGrant(
          row['id'],
          role,
          row['connections'],
          Set.unmodifiable(strips),
          RemoteGrantHold.read(row),
          row['main_faders'] == true,
          row['device'],
          row['label'] is String ? row['label'] : null,
          row['waiting'] == true,
          unkept: row['unkept'] == true,
          shared: (names[named(row)] ?? 0) > 1,
          seen: switch (row['seen']) {
            final int seconds => DateTime.fromMillisecondsSinceEpoch(
              seconds * 1000,
            ),
            _ => null,
          },
        ),
      );
    }
    return RemoteAccessView._(
      data['revision'],
      initial,
      data['persistent'],
      data['guards_new'] != false,
      catalogue['driver'],
      catalogue['epoch'],
      List.unmodifiable(targets.values),
      List.unmodifiable(clients),
    );
  }
}

/// A captured revision and mixer session remain attached to the reviewed
/// edit even if the host refreshes while the owner is choosing strips.
class RemoteAccessEdit {
  const RemoteAccessEdit(
    this.view,
    this.role, {
    this.client,
    this.strips = const {},
    this.mainFaders = false,
  });
  final RemoteAccessView view;
  final RemoteRole role;
  final RemoteClientGrant? client;
  final Set<String> strips;
  final bool mainFaders;

  bool get protectNew =>
      client != null &&
      (view.guardsNew || client!.unkept) &&
      role != RemoteRole.full &&
      view.defaultRole == RemoteRole.full;

  bool current(RemoteAccessView? latest) =>
      latest != null &&
      latest.revision == view.revision &&
      latest.epoch == view.epoch &&
      latest.driver == view.driver &&
      latest.defaultRole == view.defaultRole &&
      (client == null || latest.clients.any((c) => c.id == client!.id));

  Map<String, dynamic> get body => {
    'revision': view.revision,
    'scope': client == null ? 'default' : 'client',
    'role': role.wire,
    if (client != null) 'client_id': client!.id,
    if (role == RemoteRole.musician) ...{
      'driver': view.driver,
      'epoch': view.epoch,
      'strips': strips.toList(),
      'main_faders': mainFaders,
    },
    if (role == RemoteRole.full || client == null) 'confirmed': true,
    if (protectNew) 'protect_new': true,
  };

  bool applied(RemoteAccessView? updated) {
    if (updated == null || updated.revision <= view.revision) return false;
    if (client == null) return updated.defaultRole == role;
    final row = updated.clients.where((c) => c.id == client!.id).singleOrNull;
    return row != null &&
        row.hold == null &&
        row.role == role &&
        row.stripKeys.length == strips.length &&
        row.stripKeys.containsAll(strips) &&
        (role != RemoteRole.musician || row.mainFaders == mainFaders) &&
        (!protectNew || updated.defaultRole == RemoteRole.readOnly);
  }
}

/// What is chosen for a joined device and not applied yet.
class RemoteAccessDraft {
  const RemoteAccessDraft(this.client, this.strips, this.mainFaders);

  /// The id of the device.
  final String client;

  /// Channels and mixes.
  final Set<String> strips;
  final bool mainFaders;
}
