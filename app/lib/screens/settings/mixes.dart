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
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      _LayoutSetupSection(store: store, toast: toast),
      _LayoutFileSection(store: store, toast: toast),
      _mixes(context),
    ],
  );

  Widget _mixes(BuildContext context) {
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
    final unavailable = store.mixes.unavailableReason;
    if (unavailable != null) {
      return _Section(title: 'Local mixes', children: [
        Padding(padding: const EdgeInsets.all(16), child: Text(unavailable)),
      ]);
    }
    final mixes = store.mixes.mixes;
    Widget actions(List<Widget> children) => Padding(
          padding: EdgeInsets.only(top: wide ? 20 : 16),
          child: ConsoleActionGroup(
            spacing: wide ? 14 : 10,
            runSpacing: wide ? 14 : 10,
            children: children,
          ),
        );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _Section(
          title: 'Local mixes',
          children: [
            if (mixes.isEmpty)
              Padding(
                padding: EdgeInsets.symmetric(
                  horizontal: 16,
                  vertical: wide ? 32 : 22,
                ),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      'No mixes saved yet',
                      style: TextStyle(
                        fontFamily: AppDesign.font,
                        fontSize: AppDesign.rowLabel,
                        height: wide ? 1.25 : 24 / 18,
                        fontWeight: FontWeight.w500,
                        color: ConsolePalette.of(context).text,
                      ),
                    ),
                  ],
                ),
              )
            else
              for (final m in mixes)
                _MixRow(
                  mix: m,
                  onExport: () async {
                    await store.exportMix(m);
                    toast('Mix exported');
                  },
                  onDelete: () => confirm(
                    title: 'Delete ${m.name}?',
                    body:
                        'This local mix will be removed from this device. Your connected mixer will not change.',
                    action: 'Delete mix',
                    onConfirm: () async {
                      await store.deleteMix(m);
                      toast('Mix deleted');
                    },
                  ),
                ),
          ],
        ),
        actions([
          _PrimaryButton(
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
          _PlainButton(label: 'Open offline mixer', onTap: onOpenMixer),
        ]),
        _Section(
          title: 'Backups',
          children: [
            _PrefRow(
              label: 'Back up changes automatically',
              desc: 'Copies of mixes and layouts here',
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
        actions([
          _PlainButton(
            label: 'Export backup',
            icon: Icons.download_outlined,
            onTap: () async {
              await store.exportBackup();
              toast('Backup exported');
            },
          ),
          _PlainButton(
            label: 'Import backup',
            icon: Icons.upload_outlined,
            onTap: () async {
              final res = await store.importBackup();
              if (res == 'cancelled') return;
              final n = int.tryParse(res);
              if (n == null) {
                toast(res);
              } else if (n == 0) {
                toast('Nothing valid to import');
              } else {
                toast('$n mix${n == 1 ? '' : 'es'} imported');
              }
            },
          ),
        ]),
        const _Note(
          'An exported backup holds local mixes only.',
        ),
      ],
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
    final palette = ConsolePalette.of(context);
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
    return Padding(
      padding: EdgeInsets.symmetric(
        horizontal: 16,
        vertical: wide ? 22 : 16,
      ),
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  mix.name,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontFamily: AppDesign.font,
                    fontSize: AppDesign.rowLabel,
                    fontWeight: FontWeight.w500,
                    color: palette.text,
                  ),
                ),
                SizedBox(height: wide ? 7 : 4),
                Text(
                  mix.mixerModel,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontFamily: AppDesign.font,
                    fontSize: AppDesign.body,
                    color: palette.mutedText,
                  ),
                ),
              ],
            ),
          ),
          _IconBtnInline(
            tooltip: 'Export ${mix.name}',
            onTap: onExport,
            icon: Icons.download_outlined,
          ),
          const SizedBox(width: 6),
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
    final blocked = layouts.unavailable;
    Widget layout(String label, String? reason, Future<void> Function() run) =>
        reason == null
        ? _ActionRow(label: label, onTap: run)
        : _PrefRow(
            label: label,
            desc: reason,
            trailing: const _ValueText('Unavailable'),
          );
    final backups = layouts.backups;
    return _Section(
      title: 'Mixer layout',
      children: [
        layout('Save to a file', blocked, () async {
          if (await layouts.save()) toast('Layout saved');
        }),
        if (layouts.canShare)
          layout('Share', blocked, () async {
            if (await layouts.share()) toast('Layout shared');
          }),
        layout('Open a file', blocked, () async {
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
        Builder(
          builder: (anchor) => layout(
            'Starting layouts',
            blocked,
            () => _startFrom(context, anchor),
          ),
        ),
        layout(
          'Go back to previous layout',
          layouts.hasPrevious ? null : 'No earlier layout yet',
          () async {
            await layouts.goBack();
            toast('Previous layout is back');
          },
        ),
        Builder(
          builder: (anchor) => layout(
            'Earlier layouts',
            blocked ??
                (backups.isNotEmpty
                    ? null
                    : store.prefs.autoBackup
                    ? 'Kept before each change. None yet'
                    : 'Automatic backups are off'),
            () => _earlier(context, anchor, backups),
          ),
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
      PopupMenuItem(
        enabled: !used,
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
        child: Text(used ? 'Delete: in use now' : 'Delete'),
      ),
    ]);
    await action?.call();
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final layouts = store.layouts;
    if (layouts.unavailable case final reason?) {
      return _Section(
        first: true,
        title: 'Setups',
        children: [
          _PrefRow(
            label: 'Layouts by name',
            desc: reason,
            trailing: const _ValueText('Unavailable'),
          ),
        ],
      );
    }
    final now = layouts.setup;
    Widget row(LayoutSetup setup) {
      final used = setup.id == now;
      Future<void> use() async {
        await layouts.useSetup(setup);
        toast('“${setup.name}” is in use');
      }

      return Semantics(
        button: true,
        selected: used,
        child: InkWell(
          onTap: used ? null : () => _runSettingsAction(context, use),
          child: ConsolePreferenceRow(
            label: setup.name,
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (used)
                  Icon(
                    Icons.check,
                    size: AppDesign.iconSize,
                    color: p.accent,
                    semanticLabel: 'In use',
                  ),
                const SizedBox(width: AppDesign.spaceSm),
                Builder(
                  builder: (anchor) => _IconBtnInline(
                    tooltip: 'Rename or delete ${setup.name}',
                    icon: Icons.more_horiz,
                    onTap: () => _more(context, anchor, setup, used),
                  ),
                ),
              ],
            ),
          ),
        ),
      );
    }

    return _Section(
      first: true,
      title: 'Setups',
      children: [
        for (final setup in layouts.setups) row(setup),
        InkWell(
          onTap: () => _runSettingsAction(context, () async {
            final name = await _name(context);
            if (name == null) return;
            await layouts.addSetup(name);
            toast('“$name” is in use');
          }),
          child: ConsolePreferenceRow(
            label: 'New setup',
            description: 'A copy of the present layout',
            trailing: _SettingsIcon(
              Icons.add,
              size: AppDesign.iconSize,
              color: p.mutedText,
            ),
          ),
        ),
      ],
    );
  }
}
