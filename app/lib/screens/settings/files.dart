part of '../settings.dart';

/// What this device keeps.
class _FilesDetail extends StatelessWidget {
  final SettingsStore store;
  final void Function(String) toast;
  final _OpenPage onOpen;
  const _FilesDetail({
    required this.store,
    required this.toast,
    required this.onOpen,
  });

  @override
  Widget build(BuildContext context) {
    // A browser keeps no files of its own.
    final files = store.mixes.unavailableReason == null;
    return ConsoleSections(
      children: [
        if (files) ...[
          _Row(
            'Export backup',
            arrow: Icons.download_outlined,
            onTap: (_) async {
              await store.exportBackup();
              toast('Backup exported');
            },
          ),
          _Row(
            'Import backup',
            arrow: Icons.upload_outlined,
            onTap: (_) async {
              final file = await store.pickBackup();
              if (file == null || !context.mounted) return;
              if (file.parts.isEmpty) return toast('This backup is empty');
              final meeting = await store.meetPrepared(file);
              if (!context.mounted) return;
              final chosen = await showConsoleDialog<_BackupChoice>(
                context,
                builder: (_) =>
                    _BackupParts(store: store, file: file, meeting: meeting),
              );
              if (chosen == null) return;
              await store.addBackup(
                file,
                chosen.parts,
                replacing: chosen.replacing,
              );
              toast('${_listed(chosen.parts)} added');
            },
          ),
          _Row(
            'Local mixes',
            value: '${store.mixes.mixes.length}',
            onTap: (_) => onOpen(SettingsSection.mixes),
          ),
        ],
        _Row(
          'Saved mixers',
          value: '${store.recents.items.length}',
          onTap: (_) => onOpen(SettingsSection.saved),
        ),
        _Row('App data', onTap: (_) => onOpen(SettingsSection.data)),
      ],
    );
  }
}

class _MixesDetail extends StatelessWidget {
  final SettingsStore store;
  final void Function(String) toast;
  final _SettingsConfirm confirm;
  final VoidCallback onOpenMixer;

  const _MixesDetail({
    required this.store,
    required this.toast,
    required this.confirm,
    required this.onOpenMixer,
  });

  @override
  Widget build(BuildContext context) {
    final mixes = store.mixes.mixes;
    return _Column([
      ConsoleSections(
        children: [
          _Row(
            'Import mix',
            arrow: Icons.upload_outlined,
            onTap: (_) async {
              try {
                final err = await store.importMix();
                if (err == null) {
                  toast('Mix imported');
                } else if (err != 'cancelled') {
                  toast(err);
                }
              } catch (error) {
                toast(plainError(error));
              }
            },
          ),
          _Row('Open offline mixer', onTap: (_) => onOpenMixer()),
          _SwitchRow(
            'Back up automatically',
            value: store.prefs.autoBackup,
            onChanged: (v) async {
              await store.prefs.setAutoBackup(v);
              if (v) {
                await store.mixes.snapshotBackup();
                await store.prefs.setBackupCreatedAt(
                  DateTime.now().toIso8601String(),
                );
              }
            },
          ),
          _Readout(
            'Last mix backup',
            store.prefs.backupCreatedAt.isEmpty
                ? 'Not created'
                : 'On this device',
          ),
        ],
      ),
      if (mixes.isEmpty)
        const _Line('No mixes saved yet')
      else
        ConsoleSections(
          children: [
            for (final mix in mixes)
              _ItemRow(
                name: mix.name,
                detail: mix.mixerModel,
                keys: [
                  _IconBtnInline(
                    tooltip: 'Export ${mix.name}',
                    icon: Icons.download_outlined,
                    onTap: () async {
                      await store.exportMix(mix);
                      toast('Mix exported');
                    },
                  ),
                  _IconBtnInline(
                    tooltip: 'Delete ${mix.name}',
                    onTap: () => confirm(
                      title: 'Delete ${mix.name}?',
                      body: 'This local mix will be removed from this device. Your connected mixer will not change.',
                      action: 'Delete mix',
                      onConfirm: () async {
                        await store.deleteMix(mix);
                        toast('Mix deleted');
                      },
                    ),
                  ),
                ],
              ),
          ],
        ),
    ]);
  }
}

class _SavedMixers extends StatelessWidget {
  final SettingsStore store;
  final void Function(String) toast;
  final _SettingsConfirm confirm;
  const _SavedMixers({
    required this.store,
    required this.toast,
    required this.confirm,
  });

  @override
  Widget build(BuildContext context) {
    final saved = store.recents.items;
    if (saved.isEmpty) return const _Line('No saved mixers');
    return ConsoleSections(
      children: [
        for (final mixer in saved)
          _ItemRow(
            name: mixer.title,
            detail: mixer.detail,
            keys: [
              _IconBtnInline(
                tooltip: 'Forget ${mixer.title}',
                onTap: () => confirm(
                  title: 'Forget ${mixer.title}?',
                  body: 'Remove this saved address from this device. Your mixes will stay.',
                  action: 'Forget mixer',
                  onConfirm: () async {
                    await store.recents.forget(mixer.addr);
                    toast('Mixer forgotten');
                  },
                ),
              ),
            ],
          ),
      ],
    );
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
