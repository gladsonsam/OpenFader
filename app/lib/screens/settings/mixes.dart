part of '../settings.dart';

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
  Widget build(BuildContext context) => _Sections(
    children: [
      // The layout is that of an open mixer.
      if (store.layouts.unavailable == null)
        _LayoutSetupSection(store: store, toast: toast),
      if (store.layouts.unavailable == null || store.layouts.hasPrevious)
        _LayoutFileSection(store: store, toast: toast),
      if (store.mixes.unavailableReason == null)
        ..._mixes(context)
      else if (store.layouts.unavailable != null && !store.layouts.hasPrevious)
        const _Note('Connect to a mixer to see its layouts.'),
    ],
  );

  List<Widget> _mixes(BuildContext context) {
    final mixes = store.mixes.mixes;
    return [
      _Section(
        title: 'Local mixes',
        children: [
          if (mixes.isEmpty)
            const ConsoleText('No mixes saved yet', tone: ConsoleTextTone.muted)
          else
            ConsoleSectionColumn(
              children: [
                for (final m in mixes)
                  _MixRow(
                    mix: m,
                    onExport: () async {
                      await store.exportMix(m);
                      toast('Mix exported');
                    },
                    onDelete: () => confirm(
                      title: 'Delete ${m.name}?',
                      body: 'This local mix will be removed from this device. Your connected mixer will not change.',
                      action: 'Delete mix',
                      onConfirm: () async {
                        await store.deleteMix(m);
                        toast('Mix deleted');
                      },
                    ),
                  ),
              ],
            ),
          _Keys(
            children: [
              _ActionRow(
                label: 'Import mix',
                icon: Icons.upload_outlined,
                onTap: () async {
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
              _ActionRow(label: 'Open offline mixer', onTap: onOpenMixer),
            ],
          ),
        ],
      ),
      _Section(
        title: 'Automatic backup',
        children: [
          _PrefRow(
            label: 'Back up changes automatically',
            desc: 'Local mixes, on this device',
            trailing: _Toggle(
              label: 'Back up changes automatically',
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
          ),
          _PrefRow(
            label: 'Last mix backup',
            trailing: _ValueText(
              store.prefs.backupCreatedAt.isEmpty
                  ? 'Not created'
                  : 'Saved on this device',
            ),
          ),
        ],
      ),
    ];
  }
}

/// Everything of this device in one file, to keep or to take elsewhere.
class _BackupDetail extends StatelessWidget {
  final SettingsStore store;
  final void Function(String) toast;
  const _BackupDetail({required this.store, required this.toast});

  @override
  Widget build(BuildContext context) => _Sections(
    children: [
      _Keys(
        children: [
          _ActionRow(
            label: 'Export backup',
            desc: _listed(store.backupParts),
            icon: Icons.download_outlined,
            onTap: () async {
              await store.exportBackup();
              toast('Backup exported');
            },
          ),
          _ActionRow(
            label: 'Import backup',
            icon: Icons.upload_outlined,
            onTap: () async {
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
        ],
      ),
    ],
  );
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

class _MixRow extends StatelessWidget {
  final LocalMix mix;
  final FutureOr<void> Function() onExport;
  final FutureOr<void> Function() onDelete;
  const _MixRow({
    required this.mix,
    required this.onExport,
    required this.onDelete,
  });

  @override
  Widget build(BuildContext context) {
    return ConsolePreferenceRow(
      label: mix.name,
      description: mix.mixerModel,
      inset: 0,
      trailing: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          _IconBtnInline(
            tooltip: 'Export ${mix.name}',
            onTap: onExport,
            icon: Icons.download_outlined,
          ),
          const SizedBox(width: AppDesign.spaceXs),
          _IconBtnInline(tooltip: 'Delete ${mix.name}', onTap: onDelete),
        ],
      ),
    );
  }
}

/// The layout of the mixer page, to keep or to use elsewhere.
class _LayoutFileSection extends StatelessWidget {
  final SettingsStore store;
  final void Function(String) toast;
  const _LayoutFileSection({required this.store, required this.toast});

  @override
  Widget build(BuildContext context) {
    final layouts = store.layouts;
    final ready = layouts.unavailable == null;
    Widget layout(String label, Future<void> Function() run) =>
        _ActionRow(label: label, onTap: run);
    final backups = layouts.backups;
    return _Section(
      title: 'Mixer layout',
      children: [
        _Keys(
          children: [
            if (ready)
              layout('Save to a file', () async {
                if (await layouts.save()) toast('Layout saved');
              }),
            if (ready && layouts.canShare)
              layout('Share', () async {
                if (await layouts.share()) toast('Layout shared');
              }),
            if (ready)
              layout('Open a file', () async {
                final picked = await layouts.pick();
                if (picked == null) return;
                if (!context.mounted) return;
                final open = await showConsoleConfirmation(
                  context,
                  title: 'Open this layout?',
                  message:
                      '“${picked.name}” replaces the pages, strips, buttons and colors of this mixer. You can go back to the present layout.',
                  confirmLabel: 'Open layout',
                );
                if (open == true) toast(await layouts.open(picked.file));
              }),
            if (ready)
              Builder(
                builder: (anchor) => layout(
                  'Starting layouts',
                  () => _startFrom(context, anchor),
                ),
              ),
            if (layouts.hasPrevious)
              layout('Go back to previous layout', () async {
                await layouts.goBack();
                toast('Previous layout is back');
              }),
            if (ready && backups.isNotEmpty)
              Builder(
                builder: (anchor) => layout(
                  'Earlier layouts',
                  () => _earlier(context, anchor, backups),
                ),
              ),
          ],
        ),
      ],
    );
  }

  Future<void> _startFrom(BuildContext context, BuildContext anchor) async {
    final start = await showAnchoredMenu<StartLayout>(anchor, [
      for (final start in StartLayout.values)
        PopupMenuItem(value: start, child: Text(start.label)),
    ]);
    if (start == null || !context.mounted) return;
    final open = await showConsoleConfirmation(
      context,
      title: 'Use this layout?',
      message:
          'The starting layout for ${start.label.toLowerCase()} replaces the present one. You can go back to the present layout.',
      confirmLabel: 'Use layout',
    );
    if (open != true) return;
    await store.layouts.startFrom(start);
    toast('${start.label} layout is on');
  }

  Future<void> _earlier(
    BuildContext context,
    BuildContext anchor,
    List<LayoutBackup> backups,
  ) async {
    String when(DateTime at) {
      final words = MaterialLocalizations.of(context);
      final time = words.formatTimeOfDay(
        TimeOfDay.fromDateTime(at),
        alwaysUse24HourFormat: MediaQuery.alwaysUse24HourFormatOf(context),
      );
      final today = DateUtils.isSameDay(at, DateTime.now());
      return '${today ? 'Today' : words.formatShortMonthDay(at)}, $time';
    }

    final chosen = await showAnchoredMenu<LayoutBackup>(anchor, [
      for (final backup in backups)
        PopupMenuItem(
          value: backup,
          child: Text(
            '${when(backup.at)} · ${backup.setup}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
    ]);
    if (chosen == null || !context.mounted) return;
    final open = await showConsoleConfirmation(
      context,
      title: 'Open this layout?',
      message:
          'The layout from ${when(chosen.at)} replaces the present one. You can go back to the present layout.',
      confirmLabel: 'Open layout',
    );
    if (open == true) toast(await store.layouts.open(chosen.file));
  }
}

/// Named layouts of this mixer. A tap uses one.
class _LayoutSetupSection extends StatelessWidget {
  final SettingsStore store;
  final void Function(String) toast;
  const _LayoutSetupSection({required this.store, required this.toast});

  Future<String?> _name(BuildContext context, [LayoutSetup? setup]) async {
    final name = await showConsoleTextInput(
      context,
      title: setup == null ? 'New setup' : 'Rename setup',
      fieldLabel: 'Setup name',
      hintText: 'Person or venue',
      initialValue: setup?.name ?? '',
      confirmLabel: setup == null ? 'Add' : 'Rename',
      maxLength: 36,
      validate: (value) {
        final name = value.trim().toLowerCase();
        if (name.isEmpty) return 'Enter a name.';
        return store.layouts.setups.any(
              (other) =>
                  other.id != setup?.id && other.name.toLowerCase() == name,
            )
            ? 'Choose a different name.'
            : null;
      },
    );
    return name?.trim();
  }

  Future<void> _more(
    BuildContext context,
    BuildContext anchor,
    LayoutSetup setup,
    bool used,
  ) async {
    final layouts = store.layouts;
    final action = await showAnchoredMenu<Future<void> Function()>(anchor, [
      PopupMenuItem(
        value: () async {
          final name = await _name(context, setup);
          if (name != null) await layouts.renameSetup(setup, name);
        },
        child: const Text('Rename'),
      ),
      if (!used)
        PopupMenuItem(
          value: () async {
            final delete = await showConsoleConfirmation(
              context,
              title: 'Delete “${setup.name}”?',
              message: store.prefs.autoBackup
                  ? 'Its layout stays in Earlier layouts for a while.'
                  : 'Its layout is deleted with it.',
              confirmLabel: 'Delete setup',
            );
            if (delete != true) return;
            await layouts.deleteSetup(setup);
            toast('“${setup.name}” deleted');
          },
          child: const Text('Delete'),
        ),
    ]);
    await action?.call();
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final layouts = store.layouts;
    final now = layouts.setup;
    Widget row(LayoutSetup setup) {
      final used = setup.id == now;
      Future<void> use() async {
        await layouts.useSetup(setup);
        toast('“${setup.name}” is in use');
      }

      return _KeyBody(
        label: setup.name,
        selected: used,
        endAir: AppDesign.keyAir,
        onTap: used ? null : () => _runSettingsAction(context, use),
        end: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (used)
              Icon(
                Icons.check,
                size: AppDesign.iconSize,
                color: p.text,
                semanticLabel: 'In use',
              ),
            Builder(
              builder: (anchor) => _IconBtnInline(
                tooltip: 'Rename or delete ${setup.name}',
                icon: Icons.more_horiz,
                onTap: () => _more(context, anchor, setup, used),
              ),
            ),
          ],
        ),
      );
    }

    return _Section(
      title: 'Setups',
      children: [
        _Keys(
          children: [
            for (final setup in layouts.setups) row(setup),
            _ActionRow(
              label: 'New setup',
              desc: 'A copy of the present layout',
              icon: Icons.add,
              onTap: () async {
                final name = await _name(context);
                if (name == null) return;
                await layouts.addSetup(name);
                toast('“$name” is in use');
              },
            ),
          ],
        ),
      ],
    );
  }
}
