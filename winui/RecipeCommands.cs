using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly string dragKey = $"RecipeRow-{Guid.NewGuid():N}";

    private async Task CancelRecipeJob()
    {
        if (!canCancel) return;
        await CallAsync(new { op = "cancel" });
        Notify("Stopping safely after the current operation. Completed files will remain.");
    }

    private void RegisterRecipeCommands()
    {
        Root.AllowDrop = true;
        Root.DragOver += (_, args) =>
        {
            if (!args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            args.Handled = true;
            args.AcceptedOperation = !recipeBusy && !hostDialog && initialized ? DataPackageOperation.Copy : DataPackageOperation.None;
            args.DragUIOverride.Caption = "Queue local files or top-level folder contents, or review one recipe JSON";
        };
        Root.Drop += async (_, args) =>
        {
            if (!args.DataView.Contains(StandardDataFormats.StorageItems) || recipeBusy || hostDialog) return;
            args.Handled = true;
            var deferral = args.GetDeferral();
            try
            {
                await GuardAsync(async () =>
                {
                    var items = await args.DataView.GetStorageItemsAsync();
                    await ReviewRecipeInputs(items.Select(item => item.Path).ToArray());
                });
            }
            finally { deferral.Complete(); }
        };
        void Shortcut(VirtualKey key, Func<Task> action, VirtualKeyModifiers modifiers = VirtualKeyModifiers.Control) =>
            AddAccelerator(key, modifiers, async () => { if (!recipeBusy && initialized) await GuardAsync(action); });
        const VirtualKeyModifiers shifted = VirtualKeyModifiers.Control | VirtualKeyModifiers.Shift;
        Shortcut(VirtualKey.O, PickFiles);
        Shortcut(VirtualKey.O, PickFolder, shifted);
        Shortcut(VirtualKey.D, ChooseDestination);
        Shortcut(VirtualKey.N, () => ReplaceRecipe(blank, false));
        Shortcut(VirtualKey.S, () => SaveRecipe(copyForm.Visibility == Visibility.Visible));
        Shortcut(VirtualKey.S, BeginSaveCopy, shifted);
        Shortcut(VirtualKey.I, ImportRecipe);
        Shortcut(VirtualKey.E, ExportRecipe);
        Shortcut(VirtualKey.Enter, PreviewRecipe);
        void EditorShortcut(VirtualKey key, int lastPage, Func<Task> work)
        {
            var shortcut = new KeyboardAccelerator { Key = key, Modifiers = VirtualKeyModifiers.Control };
            shortcut.Invoked += async (_, args) =>
            {
                if (hostClosing || hostCheckingClose || hostDialog || recipeBusy || !initialized || hostIndex > lastPage) return;
                if (FocusManager.GetFocusedElement(Root.XamlRoot) is TextBox or NumberBox or RichEditBox) return;
                args.Handled = true;
                await GuardAsync(work);
            };
            Root.KeyboardAccelerators.Add(shortcut);
        }
        EditorShortcut(VirtualKey.Up, 1, () => MoveSelected(-1));
        EditorShortcut(VirtualKey.Down, 1, () => MoveSelected(1));
        EditorShortcut(VirtualKey.Z, 0, () => RestoreDraft(-1));
        EditorShortcut(VirtualKey.Y, 0, () => RestoreDraft(1));
        Shortcut(VirtualKey.F5, () => hostIndex == 4 ? LoadLibrary(true) : PreviewRecipe(), VirtualKeyModifiers.None);
        AddAccelerator(VirtualKey.F, VirtualKeyModifiers.Control, () =>
        {
            if (recipeBusy) return;
            var field = hostIndex switch
            {
                4 => savedFilter,
                2 when CurrentReview => reviewSearch,
                _ => inputFilter
            };
            if (field == inputFilter && hostIndex != 1) GoTo(1);
            field.Focus(FocusState.Programmatic);
            field.SelectAll();
        });
        AddAccelerator(VirtualKey.Escape, VirtualKeyModifiers.None, async () =>
        {
            if (recipeBusy) await GuardAsync(CancelRecipeJob);
            else if (hostIndex == 0) copyForm.Visibility = Visibility.Collapsed;
            else if (hostIndex == 2) csvScroll.Visibility = Visibility.Collapsed;
            else if (hostIndex == 3) ClearHandoff();
            else if (hostIndex == 5) GoTo(0);
        });
    }

    private Task MoveSelected(int step) => hostIndex switch
    {
        0 => EditSteps(step),
        1 => MoveFile(step),
        _ => Task.CompletedTask
    };

    private void EnableRowDrag(ListViewItem row, ListView list, int index)
    {
        bool isStep = list == stepList;
        string key = dragKey + (isStep ? "-step" : "-input");
        row.CanDrag = true;
        row.AllowDrop = true;
        row.DragStarting += (_, args) =>
        {
            if (recipeBusy || hostDialog || (!isStep && inputFilter.Text.Length > 0)) { args.Cancel = true; return; }
            args.AllowedOperations = DataPackageOperation.Move;
            args.Data.Properties[key] = index;
        };
        row.DragOver += (_, args) =>
        {
            if (!args.DataView.Properties.ContainsKey(key)) return;
            args.Handled = true;
            args.AcceptedOperation = recipeBusy ? DataPackageOperation.None : DataPackageOperation.Move;
            args.DragUIOverride.Caption = isStep ? "Move step here" : "Move file here";
        };
        row.Drop += async (_, args) =>
        {
            if (recipeBusy || !args.DataView.Properties.TryGetValue(key, out object? value) || value is not int from) return;
            args.Handled = true;
            if (from == index) return;
            var deferral = args.GetDeferral();
            try
            {
                await GuardAsync(() => isStep ? MoveStep(from, index) : EditQueue(from, index, false));
            }
            finally { deferral.Complete(); }
        };
    }

    private MenuFlyoutItem RecipeMenu(string label, Func<Task> action)
    {
        var item = new MenuFlyoutItem { Text = label };
        item.Click += async (_, _) => { if (!recipeBusy) await GuardAsync(action); };
        return item;
    }

    private Task CopyRecipeText(string text)
    {
        if (text.Length == 0) { Notify("No text to copy."); return Task.CompletedTask; }
        var data = new DataPackage();
        data.SetText(text);
        bool copied = Clipboard.SetContentWithOptions(data, new ClipboardContentOptions { IsAllowedInHistory = false, IsRoamable = false });
        Notify(copied ? "Copied." : "Clipboard unavailable.");
        return Task.CompletedTask;
    }

    private async Task RevealLocalFile(JsonElement path)
    {
        var file = await StorageFile.GetFileFromPathAsync(path.GetString() ?? "");
        var options = new FolderLauncherOptions();
        options.ItemsToSelect.Add(file);
        if (!await Launcher.LaunchFolderAsync(await file.GetParentAsync(), options)) Notify("Windows could not show this file.");
    }

    private Task RevealInput()
    {
        if (inputList.SelectedIndex < 0) { Notify("Select an input first."); return Task.CompletedTask; }
        return RevealInput(inputs[shownInputs[inputList.SelectedIndex]]);
    }

    private Task RevealInput(string path) => RecipeTask("Checking the original…", async () =>
        await RevealLocalFile(await CallAsync(new { op = "inputFile", path })));

    private void InputMenu(ListViewItem row, string path, int index)
    {
        EnableRowDrag(row, inputList, index);
        var menu = new MenuFlyout();
        menu.Items.Add(RecipeMenu("Copy input path", () => CopyRecipeText(path)));
        menu.Items.Add(RecipeMenu("Show in folder", () => RevealInput(path)));
        menu.Items.Add(RecipeMenu("Move to top", () => EditQueue(index, 0, false)));
        menu.Items.Add(RecipeMenu("Move to bottom", () => EditQueue(index, inputs.Count - 1, false)));
        menu.Items.Add(RecipeMenu("Remove from queue", () => EditQueue(index, index, true)));
        row.ContextFlyout = menu;
    }
}
