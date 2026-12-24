part of '../settings.dart';

/// What this device keeps.
class _FilesDetail extends StatelessWidget {
  final SettingsStore store;
  final void Function(String) toast;
  final _SettingsConfirm confirm;
  final VoidCallback onOpenMixer;
  const _FilesDetail({
    required this.store,
    required this.toast,
    required this.confirm,
    required this.onOpenMixer,
  });

  static String _bytes(int b) =>
      b < 1024 ? '$b B' : '${(b / 1024).toStringAsFixed(1)} KB';

  @override
  Widget build(BuildContext context) {
    // A browser keeps no files of its own.
    final files = store.mixes.unavailableReason == null;
    final saved = store.recents.items;
    return _Form([
      if (files) ...[
        ConsoleFormRow('Backup', [
          _Key(
            'Export backup',
            label: 'Export',
            onTap: (_) async {
              await store.exportBackup();
              toast('Backup exported');
            },
          ),
          _Key('Import backup', label: 'Import', onTap: (_) => _add(context)),
          _toggle(
            'Back up automatically',
            'Automatic',
            store.prefs.autoBackup,
            _automatic,
          ),
        ]),
        ConsoleFormRow('Local mixes', [
          for (final mix in store.mixes.mixes)
            _Key(
              'Mix ${mix.name}',
              label: mix.mixerModel,
              value: mix.name,
              trailing: Icons.more_horiz,
              onTap: (key) => _mix(context, key, mix),
            ),
          _Key('Import mix', label: 'Import', onTap: (_) => _importMix()),
          _Key(
            'Open offline mixer',
            label: 'Work offline',
            onTap: (_) => onOpenMixer(),
          ),
        ]),
      ],
      if (saved.isNotEmpty)
        ConsoleFormRow('Saved mixers', [
          for (final mixer in saved)
            _Key(
              'Forget ${mixer.title}',
              label: mixer.detail,
              value: mixer.title,
              trailing: Icons.close,
              onTap: (_) => confirm(
                title: 'Forget ${mixer.title}?',
                body:
                    'Remove this saved address from this device. Your mixes will stay.',
                action: 'Forget mixer',
                onConfirm: () async {
                  await store.recents.forget(mixer.addr);
                  toast('Mixer forgotten');
                },
              ),
            ),
        ]),
      ConsoleFormRow('App data', [
        if (files)
          FutureBuilder<int>(
            future: store.appStorageBytes(),
            builder: (context, size) => _action(
              'Clear cache',
              value: size.hasData ? _bytes(size.data!) : '–',
              title: 'Clear cache?',
              body: 'Temporary app files will be removed. Local mixes, scenes/shows, saved mixers and preferences will stay.',
              confirmLabel: 'Clear cache',
              run: store.clearCache,
              done: 'Cache cleared',
            ),
          ),
        if (saved.isNotEmpty)
          _action(
            'Forget saved mixers',
            label: 'Forget mixers',
            title: 'Forget saved mixers?',
            body:
                '${saved.length} saved mixer(s) will be removed from this device. Your mixes will stay.',
            confirmLabel: 'Forget mixers',
            run: store.forgetMixers,
            done: 'Saved mixers forgotten',
          ),
        _action(
          'Reset preferences',
          title: 'Reset preferences?',
          body: 'Display, control, meter and connection preferences will return to their defaults. Pages, saved layouts, mixes and mixer addresses will stay.',
          confirmLabel: 'Reset preferences',
          run: store.resetPrefs,
          done: 'Preferences reset',
        ),
      ]),
      ConsoleFormRow('Delete', [
        _action(
          'Delete layouts',
          label: 'Layouts',
          danger: true,
          title: 'Delete all layouts?',
          body: 'Every page, setup, saved layout and strip setting will be removed for every mixer. You can go back to it on Mixer page.',
          confirmLabel: 'Delete layouts',
          run: store.deleteLayouts,
          done: 'Layouts deleted',
        ),
        if (files)
          _action(
            'Delete local mixes',
            label: 'Local mixes',
            danger: true,
            title: 'Delete local mixes?',
            body:
                '${store.mixes.mixes.length} local mix(es) and local backups will be removed. Scenes/shows and processor presets will stay. Export a backup first if you want to keep them.',
            confirmLabel: 'Delete mixes',
            run: store.deleteMixes,
            done: 'Local mixes deleted',
          ),
        _action(
          'Reset all app data',
          label: 'All app data',
          danger: true,
          title: 'Reset all app data?',
          body: 'Scenes, shows, local mixes, processor presets, saved mixers and preferences will be removed. So will every page, setup and saved layout, and their backups. Access limits and their passcode will stay. A connected mixer will not change.',
          confirmLabel: 'Reset app data',
          run: store.fullReset,
          done: 'App data reset',
        ),
      ]),
    ]);
  }

  /// Asks before it does something that cannot be undone.
  Widget _action(
    String name, {
    String? label,
    String? value,
    bool danger = false,
    required String title,
    required String body,
    required String confirmLabel,
    required Future<void> Function() run,
    required String done,
  }) => _Key(
    name,
    label: label,
    value: value,
    danger: danger,
    onTap: (_) => confirm(
      title: title,
      body: body,
      action: confirmLabel,
      onConfirm: () async {
        await run();
        toast(done);
      },
    ),
  );

  Future<void> _add(BuildContext context) async {
    final file = await store.pickBackup();
    if (file == null || !context.mounted) return;
    if (file.parts.isEmpty) return toast('This backup is empty');
    final meeting = await store.meetPrepared(file);
    if (!context.mounted) return;
    final chosen = await showConsoleDialog<_BackupChoice>(
      context,
      builder: (_) => _BackupParts(store: store, file: file, meeting: meeting),
    );
    if (chosen == null) return;
    await store.addBackup(file, chosen.parts, replacing: chosen.replacing);
    toast('${_listed(chosen.parts)} added');
  }

  Future<void> _automatic(bool on) async {
    await store.prefs.setAutoBackup(on);
    if (on) {
      await store.mixes.snapshotBackup();
      await store.prefs.setBackupCreatedAt(DateTime.now().toIso8601String());
    }
  }

  Future<void> _importMix() async {
    final error = await store.importMix();
    if (error == null) {
      toast('Mix imported');
    } else if (error != 'cancelled') {
      toast(error);
    }
  }

  Future<void> _mix(
    BuildContext context,
    BuildContext anchor,
    LocalMix mix,
  ) async {
    final action = await showAnchoredMenu<Future<void> Function()>(anchor, [
      PopupMenuItem(
        value: () async {
          await store.exportMix(mix);
          toast('Mix exported');
        },
        child: const Text('Export'),
      ),
      PopupMenuItem(
        value: () => confirm(
          title: 'Delete ${mix.name}?',
          body: 'This local mix will be removed from this device. Your connected mixer will not change.',
          action: 'Delete mix',
          onConfirm: () async {
            await store.deleteMix(mix);
            toast('Mix deleted');
          },
        ),
        child: const Text('Delete'),
      ),
    ]);
    await action?.call();
  }
}

/// The names of [parts] as one line.
String _listed(Set<BackupPart> parts) {
  final names = [
    for (final part in BackupPart.values)
      if (parts.contains(part)) part.label.toLowerCase(),
  ];
  final last = names.removeLast();
  final line = names.isEmpty ? last : '${names.join(', ')} and $last';
  return '${line[0].toUpperCase()}${line.substring(1)}';
}

typedef _BackupChoice = ({Set<BackupPart> parts, Set<PreparedCopy> replacing});

/// What is in a backup, to choose what comes back.
class _BackupParts extends StatefulWidget {
  final SettingsStore store;
  final BackupFile file;
  final PreparedMeeting meeting;
  const _BackupParts({
    required this.store,
    required this.file,
    required this.meeting,
  });

  @override
  State<_BackupParts> createState() => _BackupPartsState();
}

class _BackupPartsState extends State<_BackupParts> {
  late final _chosen = {
    for (final part in widget.file.parts)
      if (widget.store.backupPartClosed(part) == null) part,
  };

  /// The prepared shows that take the place of the one here.
  final _replacing = <PreparedCopy>{};

  /// Whether any prepared show comes from the backup.
  bool get _addsPrepared {
    final PreparedMeeting(:both, :unknown) = widget.meeting;
    return _replacing.isNotEmpty ||
        widget.file.prepared.length > both.length + unknown.length;
  }

  /// One show for each model, so one of the two stays.
  Widget _which(({PreparedCopy here, PreparedCopy backup, bool open}) both) {
    final (:here, :backup, :open) = both;
    return ConsoleChoicesRow<bool>(
      label: here.label,
      semanticLabel: 'Keep for ${here.label}',
      options: [
        (false, 'Here, ${here.edits}'),
        (true, 'Backup, ${backup.edits}'),
      ],
      selected: _replacing.contains(backup),
      unavailableReason: 'Close this prepared show first.',
      onSelected: open
          ? null
          : (use) => setState(
              () => use ? _replacing.add(backup) : _replacing.remove(backup),
            ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final made = widget.file.createdAt;
    return ListenableBuilder(
      listenable: widget.store,
      builder: (context, _) {
        Widget row(BackupPart part) {
          final closed = widget.store.backupPartClosed(part);
          final on = closed == null && _chosen.contains(part);
          return ConsoleCheckRow(
            label: part.label,
            checked: on,
            onTap: closed != null
                ? null
                : () => setState(
                    () => on ? _chosen.remove(part) : _chosen.add(part),
                  ),
            marks: [
              ConsoleText(
                closed ?? '${widget.file.count(part)}',
                role: ConsoleTextRole.caption,
                tone: ConsoleTextTone.muted,
              ),
            ],
          );
        }

        final parts = {
          for (final part in _chosen)
            if (widget.store.backupPartClosed(part) == null &&
                (part != BackupPart.prepared || _addsPrepared))
              part,
        };
        final PreparedMeeting(:both, :unknown) = widget.meeting;
        final prepared = _chosen.contains(BackupPart.prepared);
        return ConsoleDialog(
          title: made == null
              ? 'Add from backup'
              : 'Backup of ${MaterialLocalizations.of(context).formatMediumDate(made)}',
          content: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceMd,
            children: [
              ConsoleSections(
                children: [for (final part in widget.file.parts) row(part)],
              ),
              if (prepared && both.isNotEmpty) ...[
                const ConsoleText(
                  'There is one prepared show for each model. '
                  'Choose which to keep, by its changes:',
                ),
                for (final pair in both) _which(pair),
              ],
              if (prepared && unknown.isNotEmpty)
                ConsoleText(
                  'Not added, this version does not know the mixer: '
                  '${unknown.map((show) => show.label).join(', ')}',
                  tone: ConsoleTextTone.muted,
                ),
              ConsoleText(
                _replacing.isNotEmpty && prepared
                    ? 'Everything else is added beside what is here.'
                    : 'Added beside what is here. Nothing is replaced.',
                tone: ConsoleTextTone.muted,
              ),
            ],
          ),
          actions: consoleDialogActions(
            context,
            confirmLabel: 'Add',
            onConfirm: parts.isEmpty
                ? null
                : () => Navigator.pop<_BackupChoice>(context, (
                    parts: parts,
                    replacing: {..._replacing},
                  )),
          ),
        );
      },
    );
  }
}
