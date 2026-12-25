Backup setup for mycar
Written by Upfit. Single player (LSPDFR) only. Not tested in game yet.

The car must be installed and must spawn. A backup entry for a car that is not
installed can crash LSPDFR.

----------------------------------------------------------------------
STOCK LSPDFR 0.4.9
----------------------------------------------------------------------

Nothing to do by hand. Installing this package with LML should put this file into
the GTA V folder:
  lspdfr/data/custom/agency_upfit_mycar.xml
If it is not there afterwards, copy it from the package's gamefiles folder.

In game: go on duty, open the backup menu, switch the agency at the top to
"County Cruiser" and call a patrol unit.

You also chose "Answer normal calls". That adds:
  lspdfr/data/custom/backup_upfit_mycar.xml
This part is a guess. It is not known whether LSPDFR adds the car to the usual
police of the area or uses it instead of them. If the usual police stop coming,
delete this one file. No file of LSPDFR itself was changed.
Mount Chiliad has its own entry in LSPDFR, so calls there probably do not use
this car.

Removing it: when you uninstall the package, look into lspdfr/data/custom and
delete the files with upfit_mycar in their name if they are still there.

----------------------------------------------------------------------
ULTIMATE BACKUP
----------------------------------------------------------------------

Nothing is installed for this plugin yet. You paste one block, or both:
  1_vehicle_line.txt   the car joins the normal patrol cars
  2_special_unit.txt   the car gets its own entry in the backup menu:
                       "County Cruiser"
Both are in backup_setup/UltimateBackup/. They are pieces, not complete files:
do not copy them into the plugin's folder.

Before you start
  - Install the car first and check that it spawns.
  - In the GTA V folder open plugins/LSPDFR/UltimateBackup/
  - Make a copy of every file you are going to change.
  - Use Notepad or another plain text editor. Do not change anything else.

Block 1: join the normal patrol cars
  File: DefaultRegions.xml
  Go to, one inside the other:
    <UltimateBackup> <LocalPatrol> <LosSantosCity> <VehicleSet> <Vehicles>
    <UltimateBackup> <LocalPatrol> <LosSantosCounty> <VehicleSet> <Vehicles>
    <UltimateBackup> <LocalPatrol> <BlaineCounty> <VehicleSet> <Vehicles>
    <UltimateBackup> <LocalPatrol> <NorthYankton> <VehicleSet> <Vehicles>
  Paste the whole text of 1_vehicle_line.txt on a new line just above the
  closing </Vehicles>. Do this once in each of the places above.
  If there is more than one <VehicleSet>, use the one with the usual patrol cars.
  The car then uses the officers and weapons of that <VehicleSet>.

  Then set the chances. The chance numbers of all cars in one <Vehicles> list
  must add up to 100. This car has 25, so the others share 75.
  Example with three other cars: 25, 25 and 25.

  Special areas. CustomRegions.xml has separate lists for some zones, and there
  they replace the list you just edited. Without this step the car does not
  come to:
    Los Santos Airport (zone AIRP, in LosSantosCity)
    High Crime Areas (zone STRAW, in LosSantosCity)
    San Andreas Parks (zone CMSW, in LosSantosCity)
    High Crime Areas (zone DAVIS, in LosSantosCounty)
    San Andreas Parks (zone LACT, TATAMO, in LosSantosCounty)
    San Andreas Parks (zone CANNY, MTCHIL, SANCHIA, CCREAK, MTGORDO, MTJOSE, PALFOR, NCHU, in BlaineCounty)
  To add it there, paste the same block in CustomRegions.xml into:
    <UltimateBackup> <LocalPatrol> <CustomRegion> <VehicleSet> <Vehicles>
  of the area you want, once per area, and set the chances to 100 again.
  The car comes with the officers of that list (rangers in the parks).
  These are the areas the plugin ships with; yours may have others.

Block 2: own entry in the menu
  File: SpecialUnits.xml
  Paste the whole text of 2_special_unit.txt on a new line just above the last
  line, </UltimateBackup>.
  The unit is defined only for the areas you ticked in Upfit. What the plugin does
  when you call it somewhere else is not known.

Afterwards
  - Start the game again.
  - If the plugin does not start, a tag is broken: put your copy back and retry.
  - An update of the plugin may overwrite its XML files. Paste the blocks again then.
  - If you paste a newer version of a block, delete the old one first.

Removing it (do this before you remove the car)
  Delete everything from <!-- Upfit: mycar begin --> to
  <!-- Upfit: mycar end -->, these two lines included, in every file you
  pasted into. Then set the chances of the other cars back to a total of 100.
  Do not simply put your old copy back if you changed the file since.

----------------------------------------------------------------------
POLICING REDEFINED
----------------------------------------------------------------------

Nothing is installed for this plugin yet. You paste one block, or both:
  1_vehicle_line.txt   the car joins the normal patrol cars
  2_special_unit.txt   the car gets its own entry in the backup menu:
                       "County Cruiser"
Both are in backup_setup/PolicingRedefined/. They are pieces, not complete files:
do not copy them into the plugin's folder.

Before you start
  - Install the car first and check that it spawns.
  - In the GTA V folder open plugins/LSPDFR/PolicingRedefined/Backup/
  - Make a copy of every file you are going to change.
  - Use Notepad or another plain text editor. Do not change anything else.

Block 1: join the normal patrol cars
  File: DefaultRegions.xml
  Go to, one inside the other:
    <PolicingRedefined> <LocalPatrol> <LosSantosCity> <VehicleDivision> <Vehicles>
    <PolicingRedefined> <LocalPatrol> <LosSantosCounty> <VehicleDivision> <Vehicles>
    <PolicingRedefined> <LocalPatrol> <BlaineCounty> <VehicleDivision> <Vehicles>
    <PolicingRedefined> <LocalPatrol> <NorthYankton> <VehicleDivision> <Vehicles>
    <PolicingRedefined> <LocalPatrol> <CayoPerico> <VehicleDivision> <Vehicles>
  Paste the whole text of 1_vehicle_line.txt on a new line just above the
  closing </Vehicles>. Do this once in each of the places above.
  If there is more than one <VehicleDivision>, use the one with the usual patrol cars.
  The car then uses the officers and weapons of that <VehicleDivision>.

  Then set the chances. The chance numbers of all cars in one <Vehicles> list
  must add up to 100. This car has 25, so the others share 75.
  Example with three other cars: 25, 25 and 25.

  Special areas. CustomRegions.xml has separate lists for some zones, and there
  they most likely replace the list you just edited. Without this step the car does not
  come to:
    Los Santos Airport (zone AIRP, in LosSantosCity)
    High Crime Areas (zone STRAW, in LosSantosCity)
    San Andreas Parks (zone CMSW, in LosSantosCity)
    High Crime Areas (zone DAVIS, in LosSantosCounty)
    San Andreas Parks (zone LACT, TATAMO, in LosSantosCounty)
    San Andreas Parks (zone CANNY, MTCHIL, SANCHIA, CCREAK, MTGORDO, MTJOSE, PALFOR, NCHU, in BlaineCounty)
  To add it there, paste the same block in CustomRegions.xml into:
    <PolicingRedefined> <LocalPatrol> <CustomRegion> <VehicleDivisions> <VehicleDivision> <Vehicles>
  of the area you want, once per area, and set the chances to 100 again.
  The car comes with the officers of that list (rangers in the parks).
  These are the areas the plugin ships with; yours may have others.

Block 2: own entry in the menu
  File: SpecialUnits.xml
  Paste the whole text of 2_special_unit.txt on a new line just above the last
  line, </PolicingRedefined>.
  The unit is defined only for the areas you ticked in Upfit. What the plugin does
  when you call it somewhere else is not known.

Afterwards
  - Go off duty and on duty again. The plugin reads the files then.
  - If the plugin does not start, a tag is broken: put your copy back and retry.
  - An update of the plugin may overwrite its XML files. Paste the blocks again then.
  - If you paste a newer version of a block, delete the old one first.

Removing it (do this before you remove the car)
  Delete everything from <!-- Upfit: mycar begin --> to
  <!-- Upfit: mycar end -->, these two lines included, in every file you
  pasted into. Then set the chances of the other cars back to a total of 100.
  Do not simply put your old copy back if you changed the file since.
