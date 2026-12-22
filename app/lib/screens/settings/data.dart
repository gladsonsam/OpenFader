part of '../settings.dart';

class _DataDetail extends StatelessWidget {
  final SettingsStore store;
  final void Function(String) toast;
  final _SettingsConfirm confirm;

  const _DataDetail({
    required this.store,
    required this.toast,
    required this.confirm,
  });

  static String _bytes(int b) =>
      b < 1024 ? '$b B' : '${(b / 1024).toStringAsFixed(1)} KB';

  @override
  Widget build(BuildContext context) {
    Widget action(
            {required String label,
            bool danger = false,
            required String title,
            required String Function() body,
            required String confirmLabel,
            required Future<void> Function() run,
            required String done}) =>
        _ActionRow(
          label: label,
          danger: danger,
          onTap: () => confirm(
            title: title,
            body: body(),
            action: confirmLabel,
            onConfirm: () async {
              await run();
              toast(done);
            },
          ),
        );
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
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _Section(
          first: true,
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
              await confirm(
                title: 'Open this layout?',
                body:
                    '“${picked.name}” replaces the pages, strips, buttons and colors of this mixer. You can go back to the present layout.',
                action: 'Open layout',
                onConfirm: () async => toast(await layouts.open(picked.file)),
              );
            }),
            layout(
              'Go back to previous layout',
              layouts.hasPrevious ? null : 'No earlier layout yet',
              () async {
                await layouts.goBack();
                toast('Previous layout is back');
              },
            ),
          ],
        ),
        _Section(
          title: 'On this device',
          children: [
            _PrefRow(
              label: 'Local mixes',
              trailing: _ValueText('${store.mixes.mixes.length}'),
            ),
            _PrefRow(
              label: 'Saved mixers',
              trailing: _ValueText('${store.recents.items.length}'),
            ),
            _PrefRow(
              label: 'App storage',
              trailing: FutureBuilder<int>(
                future: store.appStorageBytes(),
                builder: (context, snap) => _ValueText(
                  snap.hasError
                      ? 'Unavailable'
                      : (snap.hasData ? _bytes(snap.data!) : 'Calculating'),
                ),
              ),
            ),
          ],
        ),
        _Section(
          title: 'Manage data',
          children: [
            action(
                label: 'Clear cache',
                title: 'Clear cache?',
                body: () =>
                    'Temporary app files will be removed. Local mixes, scenes/shows, saved mixers and preferences will stay.',
                confirmLabel: 'Clear cache',
                run: store.clearCache,
                done: 'Cache cleared'),
            action(
                label: 'Forget saved mixers',
                title: 'Forget saved mixers?',
                body: () =>
                    '${store.recents.items.length} saved mixer(s) will be removed from this device. Your mixes will stay.',
                confirmLabel: 'Forget mixers',
                run: store.forgetMixers,
                done: 'Saved mixers forgotten'),
            action(
                label: 'Reset preferences',
                title: 'Reset preferences?',
                body: () =>
                    'Display, meter and connection preferences will return to their defaults. Pages, saved layouts, mixes and mixer addresses will stay.',
                confirmLabel: 'Reset preferences',
                run: store.resetPrefs,
                done: 'Preferences reset'),
          ],
        ),
        _Section(
          title: 'Reset',
          children: [
            action(
                label: 'Delete layouts',
                danger: true,
                title: 'Delete all layouts?',
                body: () =>
                    'Every page, arranged control, saved layout and channel strip setting will be removed for every mixer. You can go back to the previous layout.',
                confirmLabel: 'Delete layouts',
                run: store.deleteLayouts,
                done: 'Layouts deleted'),
            action(
                label: 'Delete local mixes',
                danger: true,
                title: 'Delete local mixes?',
                body: () =>
                    '${store.mixes.mixes.length} local mix(es) and local backups will be removed. Scenes/shows and processor presets will stay. Export a backup first if you want to keep them.',
                confirmLabel: 'Delete mixes',
                run: store.deleteMixes,
                done: 'Local mixes deleted'),
            action(
                label: 'Reset all app data',
                danger: true,
                title: 'Reset all app data?',
                body: () =>
                    'Local scenes/shows will be reset through the engine first, then local mixes, backups, processor presets, saved mixers, cache and preferences will be removed. Access limits and their passcode will stay. Unlock access policy before continuing. A connected mixer will not be reset.',
                confirmLabel: 'Reset app data',
                run: store.fullReset,
                done: 'App data reset'),
          ],
        ),
      ],
    );
  }
}
