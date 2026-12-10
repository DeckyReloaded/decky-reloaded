# The Python host (decky_loader/forkhost.py), started by the core in place of main.py. The relative imports need this file.
if __name__ == "__main__":  # not when a plugin's `multiprocessing` imports the main module again
    from decky_loader.forkhost import main
    main()
